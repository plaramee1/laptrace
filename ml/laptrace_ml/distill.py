"""Teach a mix (#384) to one network, so the night loop can learn from it again.

A mix drives each stretch of track with the model that drives it best, but the night loop
fine-tunes one network: from a mix it would train only the base. This writes a single
network that drives like the whole mix: DAgger (bc.py) with the mix as the teacher, in the
car the base's last system identification fitted to the game (the night loop's "corrected
car"). The student starts from the base's weights, so the stretches the base already drives
need little change; each round labels every state the student reaches with what the mix
would do there, so it also learns to recover from its own mistakes.

    python -m laptrace_ml.distill --mix-run MIX_RUN --combo C --db DB_COPY --out NEW_RUN [--sysid-run RUN]

Writes NEW_RUN in nightlearn's shape: work/rl/<combo>.rl.pt (+ .rl.json, .distill.json)
and work/data (copied from the mix run).
"""

from __future__ import annotations

import argparse
import json
import shutil
import sqlite3
import time
from pathlib import Path

import torch


def section_weight(s: torch.Tensor, secs: list, length: float, blend: float) -> torch.Tensor:
    """drive.Mix.weight over a batch of stations."""
    h = blend / 2.0
    w = torch.zeros_like(s)
    for a, b in secs:
        for x in (s, s + length, s - length):
            w = torch.maximum(w, torch.minimum(torch.minimum(torch.ones_like(s), (x - a + h) / blend), (b + h - x) / blend))
    return w.clamp(min=0.0)


def mix_teacher(base, members: list, length: float, blend: float):
    """teacher(env) -> the mix's raw actions for every car of env (drive.Mix, batched)."""

    @torch.no_grad()
    def teacher(env) -> torch.Tensor:
        s = torch.remainder(env.s.float(), length)
        ws = [section_weight(s, secs, length, blend) for _, secs in members]
        tot = sum(ws) if ws else torch.zeros_like(s)
        scale = torch.where(tot > 1.0, 1.0 / tot.clamp(min=1e-6), torch.ones_like(tot))
        ws = [w * scale for w in ws]
        rest = 1.0 - sum(ws) if ws else torch.ones_like(s)
        out = rest[:, None] * base(env.hist)
        for (actor, _), w in zip(members, ws):
            if bool((w > 0).any()):
                out = out + w[:, None] * actor(env.hist)
        return out

    return teacher


def distill(mix_run: Path, combo: str, db: Path, out: Path, dev, sysid_run: Path | None = None, rounds: int = 10, envs: int = 256,
            steps: int = 600, epochs: int = 3, log=print) -> dict:
    from . import sysid as S
    from .bc import dagger, load_actor
    from .drive import steer_fit
    from .rl import EVAL_CARS, random_cars

    rl_dir = mix_run / "work" / "rl"
    spec = json.loads((rl_dir / f"{combo}.mix.json").read_text())
    base_path = rl_dir / f"{combo}.rl.pt"
    data = mix_run / "work" / "data"
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    track, _ = S.load_track(data, combo, conn)
    meta = json.loads((rl_dir / f"{combo}.rl.json").read_text())
    if sysid_run is None and meta.get("parent"):
        sysid_run = Path(meta["parent"]).parents[2]  # the base's run: .../<run>/work/rl/<combo>.rl.pt
    sj_path = sysid_run / "sysid" / f"{combo}.sysid.json" if sysid_run else None
    if sj_path and sj_path.is_file():
        track = S.corrected(track, json.loads(sj_path.read_text()))
        log(f"{combo}: the corrected car of {sj_path}")
    else:
        log(f"{combo}: no system identification found: the sim3 car")
    student, norm, d_in = load_actor(base_path, dev)
    teacher_base, _, _ = load_actor(base_path, dev)
    teacher_base.eval()
    members = []
    for m in spec["members"]:
        a, mnorm, md = load_actor(Path(m["model"]), dev)
        if md != d_in or any(not torch.allclose(torch.as_tensor(mnorm[k], dtype=torch.float64), torch.as_tensor(norm[k], dtype=torch.float64)) for k in ("mu", "sd", "steer_mu", "steer_sd")):
            raise SystemExit(f"{m['model']} reads its inputs differently from the base")
        a.eval()
        members.append((a, [tuple(x) for x in m["sections"]]))
    teacher = mix_teacher(teacher_base, members, track.length, float(spec.get("blend_m", 20.0)))
    t0 = time.time()
    cars = [{}] + random_cars(EVAL_CARS, 1000)
    student, hist, best = dagger(track, student, norm, dev, rounds=rounds, envs=envs, steps=steps, cars=cars, epochs=epochs, teacher=teacher, keep="last", log=log)
    secs = round(time.time() - t0, 1)

    dst = out / "work" / "rl"
    dst.mkdir(parents=True, exist_ok=True)
    if not (out / "work" / "data").exists():
        shutil.copytree(data, out / "work" / "data")
    ck = torch.load(base_path, map_location="cpu", weights_only=False)
    ck = dict(ck, actor={k: v.detach().cpu() for k, v in student.state_dict().items()}, parent=str(base_path))
    ck.pop("critic", None)
    torch.save(ck, dst / f"{combo}.rl.pt")
    res = dict(combo=combo, mix=str(base_path), members=spec["members"], sysid=str(sj_path) if sj_path else None, history=hist, best=best, train_seconds=secs)
    (dst / f"{combo}.distill.json").write_text(json.dumps(res, indent=1, default=float))
    new_meta = {k: v for k, v in meta.items() if k not in ("mix", "history")}
    new_meta.update(parent=str(base_path), fit=steer_fit(base_path, combo) or None, distilled_from=str(base_path),
                    best_lap_s=best.get("lap_s"), train_seconds=secs)
    (dst / f"{combo}.rl.json").write_text(json.dumps(new_meta, indent=1, default=float))
    log(f"{combo}: kept round {best['round']}: lap {best['lap_s']}, reached {best['reached']:.0f} m, randomised finished "
        f"{best['rand_finished']}/{best['rand_cars']} ({secs} s) -> {dst / f'{combo}.rl.pt'}")
    return res


def main(argv=None):
    from .train import pick_device

    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--mix-run", type=Path, required=True)
    ap.add_argument("--combo", required=True)
    ap.add_argument("--db", type=Path, required=True, help="laptrace.db (opened read-only)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--sysid-run", type=Path, help="the run whose sysid/<combo>.sysid.json is the car (default: the base's run)")
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--rounds", type=int, default=10)
    ap.add_argument("--envs", type=int, default=256)
    ap.add_argument("--steps", type=int, default=600)
    ap.add_argument("--epochs", type=int, default=3)
    a = ap.parse_args(argv)
    distill(a.mix_run, a.combo, a.db, a.out, pick_device(a.gpu), a.sysid_run, a.rounds, a.envs, a.steps, a.epochs,
            log=lambda m: print(m, flush=True))


if __name__ == "__main__":
    main()
