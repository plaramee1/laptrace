"""Keep the part of a model that drives better (#384).

A night generation is kept or thrown away whole: one that takes a corner better but loses
another is rejected, and what it learnt is lost. A mix keeps both. It is a run in
nightlearn's shape whose model is the base's, plus a `<combo>.mix.json` naming other models
and the stretches of track each one drives (drive.Mix); the game, the night loop and the
models list treat it as any other model.

    python -m laptrace_ml.mix stats --logs DIR [--max-temp 1.0]
    python -m laptrace_ml.mix make --base-run RUN --combo C --out NEW_RUN --member MODEL=1600-2361 [...]

`stats` reads drive run logs (*-drive.jsonl) and prints, per model and per stretch of track,
how many runs went off there out of how many drove it: the evidence for a mix.
"""

from __future__ import annotations

import argparse
import collections
import json
import shutil
from pathlib import Path

SEG_M = 200.0


def run_sections(lines: list[dict], length: float, seg_m: float = SEG_M) -> tuple[list[int], bool] | None:
    """The stretches (station // seg_m) an RL-driven run went through, in order, and whether
    it ended off the track in the last one. None for a run the policy barely drove."""
    frames = [x for x in lines if isinstance(x, dict) and "st" in x and x.get("ph") == "rl"]
    if len(frames) < 10:
        return None
    seen: list[int] = []
    for x in frames:
        k = int((float(x["st"]) % length) // seg_m)
        if not seen or seen[-1] != k:
            seen.append(k)
    return seen, "off track" in json.dumps(lines[-1])


def model_name(path: str) -> str:
    """The run a model belongs to: .../<run>/work/rl/<combo>.rl.pt -> <run>."""
    p = Path(path)
    return p.parents[2].name if len(p.parents) > 2 else p.name


def section_stats(logs: list[Path], length: float, seg_m: float = SEG_M, max_temp: float = 1.0) -> dict:
    """{model path: {stretch: [drove through, went off]}} over runs explored at most max_temp."""
    out: dict = collections.defaultdict(lambda: collections.defaultdict(lambda: [0, 0]))
    for f in logs:
        try:
            lines = [json.loads(x) for x in f.read_text().splitlines() if x.strip()]
        except (OSError, ValueError):
            continue
        if not lines:
            continue
        head = lines[0]
        if ((head.get("explore") or {}).get("temp") or 0.0) > max_temp or not head.get("model"):
            continue
        r = run_sections(lines, length, seg_m)
        if r is None:
            continue
        seen, off = r
        st = out[head["model"]]
        for k in seen[:-1]:
            st[k][0] += 1
        st[seen[-1]][1 if off else 0] += 1
    return out


def parse_member(s: str) -> tuple[str, list[tuple[float, float]]]:
    """MODEL=a-b,c-d -> (MODEL, [(a, b), (c, d)])."""
    model, _, secs = s.rpartition("=")
    if not model or not secs:
        raise ValueError(f"expected MODEL=a-b[,c-d]: {s}")
    out = []
    for part in secs.split(","):
        a, _, b = part.partition("-")
        out.append((float(a), float(b)))
    return model, out


def make(base_run: Path, combo: str, out: Path, members: list[tuple[str, list[tuple[float, float]]]], blend_m: float = 20.0) -> Path:
    from .drive import steer_fit

    src = base_run / "work" / "rl" / f"{combo}.rl.pt"
    if not src.is_file():
        raise SystemExit(f"no model at {src}")
    for m, _ in members:
        if not Path(m).is_file():
            raise SystemExit(f"no model at {m}")
    rl = out / "work" / "rl"
    rl.mkdir(parents=True, exist_ok=True)
    data = out / "work" / "data"
    if not data.exists():
        shutil.copytree(base_run / "work" / "data", data)
    dst = rl / f"{combo}.rl.pt"
    shutil.copyfile(src, dst)
    meta = json.loads(src.with_name(f"{combo}.rl.json").read_text())
    meta.update(parent=str(src), fit=steer_fit(src, combo) or None, mix=[dict(model=m, sections=s) for m, s in members])
    (rl / f"{combo}.rl.json").write_text(json.dumps(meta, indent=1))
    spec = dict(base=str(src), blend_m=blend_m, members=[dict(model=m, sections=[list(x) for x in s]) for m, s in members])
    (rl / f"{combo}.mix.json").write_text(json.dumps(spec, indent=1))
    return dst


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("stats", help="per model and stretch of track: runs that went off / runs that drove it")
    s.add_argument("--logs", type=Path, action="append", required=True)
    s.add_argument("--length", type=float, default=2361.0, help="the track's length in stations (m)")
    s.add_argument("--seg", type=float, default=SEG_M)
    s.add_argument("--max-temp", type=float, default=1.0)
    m = sub.add_parser("make", help="write a mix run")
    m.add_argument("--base-run", type=Path, required=True)
    m.add_argument("--combo", required=True)
    m.add_argument("--out", type=Path, required=True)
    m.add_argument("--member", action="append", required=True, help="MODEL=a-b[,c-d]: stations this model drives")
    m.add_argument("--blend", type=float, default=20.0)
    a = ap.parse_args(argv)
    if a.cmd == "make":
        print(make(a.base_run, a.combo, a.out, [parse_member(x) for x in a.member], a.blend))
        return
    # The night loop copies its runs into its own logs dir: count each run once.
    logs = list({f.name: f for d in a.logs for f in sorted(d.glob("*-drive.jsonl"))}.values())
    st = section_stats(logs, a.length, a.seg, a.max_temp)
    n = int(a.length // a.seg) + 1
    print("off/drove  " + " ".join(f"{int(k * a.seg):>6}" for k in range(n)))
    for model in sorted(st, key=model_name):
        cells = [f"{st[model][k][1]:>2}/{sum(st[model][k]):<3}" if sum(st[model][k]) else "    - " for k in range(n)]
        print(f"{model_name(model)[:10]:<10} " + " ".join(cells))


if __name__ == "__main__":
    main()
