"""Fine-tune settings sweep in the sim (#405): one model, several PPO settings x seeds,
each run recorded for the RL driver page's Experiments card (experiment.py).

    python -m laptrace_ml.sweep --experiment ft-settings-1 --run-dir <gen dir> \\
        --set base='{}' --set lr3e-4='{"lr": 3e-4}' --seeds 0 1 --updates 150
    ... --set combo='{"gas_floor": 0.6, "reward": "ideal", "off_penalty": 5}' --save

`--run-dir` is a night generation (or any run with work/data, work/rl/<combo>.rl.pt
and sysid/<combo>.sysid.json): the policy is fine-tuned in its corrected car with
finetune_real's settings, changed by each --set. Read a COPY of the database (--db).
No GPU training while a game runs: the caller checks (rigbusy / nightlearn.wait_free).
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import time
from pathlib import Path

from . import experiment as X


def load(run_dir: Path, combo: str, db: Path, dev):
    import torch

    from . import sysid as S

    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    t0, _ = S.load_track(run_dir / "work" / "data", combo, conn)
    t1 = S.corrected(t0, json.loads((run_dir / "sysid" / f"{combo}.sysid.json").read_text()))
    ck = torch.load(run_dir / "work" / "rl" / f"{combo}.rl.pt", map_location="cpu", weights_only=False)
    return t1, ck


def one(track, ck, dev, rec: X.Recorder, over: dict, seed: int, updates: int, envs: int, minutes: float, save: bool = False):
    """One fine-tune; `over` may also set gas_floor, reward and off_penalty (data.train_settings).
    `save`: the best actor next to the run's record, as <run>.pt (a model drive.py can load)."""
    import torch

    from .finetune_real import train_args
    from .rl import ppo, settings_norm
    from .train import GRU

    a = train_args(updates, minutes, envs, seed, None)
    for k, v in over.items():
        setattr(a, k, tuple(v) if isinstance(v, list) else v)
    norm = settings_norm(ck["norm"], a)
    t = time.time()
    try:
        _, _, _, best = ppo(track, GRU(ck["d_in"]).to(dev), norm, ck["d_in"], dev, a, log=lambda s: None, init_state=ck["actor"], on_eval=rec.point)
    except Exception as e:  # one bad setting must not end the sweep
        rec.done(note=f"{type(e).__name__}: {e}", failed=True)
        return None
    if save and best and best.get("state") is not None:
        torch.save(dict(actor={k: x.cpu() for k, x in best["state"].items()}, norm=norm, d_in=ck["d_in"], best_update=best["update"],
                        lap_s=best.get("lap_s"), env_kind="dynamic", experiment=rec.d["experiment"], run=rec.d["run"]), rec.path.with_suffix(".pt"))
    rec.done(best, note=f"{time.time() - t:.0f} s")
    return best


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--experiment", required=True)
    p.add_argument("--run-dir", type=Path, required=True)
    p.add_argument("--combo", default="ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup")
    p.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    p.add_argument("--set", action="append", default=[], metavar="NAME=JSON", help="a setting to try (rl.ppo / finetune_real.train_args fields)")
    p.add_argument("--seeds", type=int, nargs="+", default=[0, 1])
    p.add_argument("--updates", type=int, default=150)
    p.add_argument("--envs", type=int, default=512)
    p.add_argument("--minutes", type=float, default=60.0)
    p.add_argument("--save", action="store_true", help="keep each run's best model as <models>/experiments/<experiment>/<run>.pt")
    p.add_argument("--gpu", default="3070")
    p.add_argument("--models", type=Path, default=None, help="the server's models root (default: $LAPTRACE_MODELS)")
    a = p.parse_args(argv)
    from .train import pick_device

    dev = pick_device(a.gpu)
    track, ck = load(a.run_dir, a.combo, a.db, dev)
    sets = [(s.split("=", 1)[0], json.loads(s.split("=", 1)[1])) for s in a.set] or [("base", {})]
    for name, over in sets:
        for seed in a.seeds:
            cfg = dict(over, seed=seed)
            rec = X.Recorder(a.experiment, f"{name}-s{seed}", config=cfg, total=a.updates, title=f"{name} · seed {seed}", models=a.models)
            best = one(track, ck, dev, rec, over, seed, a.updates, a.envs, a.minutes, a.save)
            print(json.dumps(dict(run=f"{name}-s{seed}", best_lap=None if best is None else best.get("lap_s"), best_update=None if best is None else best.get("update"))), flush=True)


if __name__ == "__main__":
    main()
