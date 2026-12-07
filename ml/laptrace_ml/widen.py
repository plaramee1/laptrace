"""Give a trained policy the car's own motion as inputs (#377), without losing what it learnt.

A 23-input policy sees only where the car is (speed, offset, heading error, the curvature
ahead). This writes a copy that reads DYN_OBS as well -- yaw rate, lateral and longitudinal
acceleration, the steering applied, and the slide (yaw rate - ay / v) -- with the weights from
the new inputs set to zero, so it drives exactly like its parent until fine-tuning
(finetune_real / the night loop) teaches it to use them.

    python -m laptrace_ml.widen --parent-run RUN --combo C --out NEW_RUN

RUN and NEW_RUN are runs in nightlearn's shape: work/rl/<combo>.rl.pt (+ .rl.json) and
work/data (the sim3 dataset, copied).
"""

from __future__ import annotations

import argparse
import json
import shutil
from pathlib import Path

import torch

from .data import BASE_OBS, DYN_OBS, has_dyn, widen_norm


def widen_state(actor: dict, d_old: int, d_new: int) -> dict:
    """An Actor state_dict for d_new inputs: the old weights, zeros for the new inputs."""
    out = {k: v.clone() for k, v in actor.items()}
    w = actor["gru.gru.weight_ih_l0"]  # (3 * hidden, d_old)
    out["gru.gru.weight_ih_l0"] = torch.cat([w, torch.zeros(w.shape[0], d_new - d_old, dtype=w.dtype)], dim=1)
    w = actor["gru.out.0.weight"]  # (64, hidden + d_old): [GRU state, last input]
    out["gru.out.0.weight"] = torch.cat([w, torch.zeros(w.shape[0], d_new - d_old, dtype=w.dtype)], dim=1)
    return out


def widen(parent_run: Path, combo: str, out: Path) -> Path:
    from .drive import steer_fit

    src = parent_run / "work" / "rl" / f"{combo}.rl.pt"
    ck = torch.load(src, map_location="cpu", weights_only=False)
    if has_dyn(ck["norm"]):
        raise SystemExit(f"{src} already reads {', '.join(DYN_OBS)}")
    d_new = BASE_OBS + len(DYN_OBS)
    rl = out / "work" / "rl"
    rl.mkdir(parents=True, exist_ok=True)
    data = out / "work" / "data"
    if not data.exists():
        shutil.copytree(parent_run / "work" / "data", data)
    new = dict(ck, actor=widen_state(ck["actor"], ck["d_in"], d_new), norm=widen_norm(ck["norm"]), d_in=d_new, parent=str(src))
    new.pop("critic", None)  # the critic's input changed too; fine-tuning starts a new one
    dst = rl / f"{combo}.rl.pt"
    torch.save(new, dst)
    meta = dict(combo=combo, env_kind=ck.get("env_kind", "dynamic"), rand=True, parent=str(src), widened=list(DYN_OBS),
                fit=steer_fit(src, combo) or None)
    (rl / f"{combo}.rl.json").write_text(json.dumps(meta, indent=1))
    return dst


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--parent-run", type=Path, required=True)
    ap.add_argument("--combo", required=True)
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args(argv)
    print(widen(a.parent_run, a.combo, a.out))


if __name__ == "__main__":
    main()
