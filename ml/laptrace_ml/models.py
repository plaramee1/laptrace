"""Which phase-3 model drives (#220).

EVO Kyalami, 2026-12-03: the drives used models from `2026-12-02-sim3/`, a
training run still in progress (no README, attempts in `work/`), and one drive
ran the Road America MX-5 model on Kyalami / Ferrari 296 GT3. Now:

* a model drives only the combo it was trained for: game, track, layout and
  car exactly (its file name, `<combo>.rl.pt`, and the combo in its
  `.rl.json` when that names one). Anything else is refused, even when chosen;
* without a choice, the newest `<combo>.rl.pt` from a **finished** run: a
  folder directly under the models root holding a `README.md` (what every
  finished run gets) or a `DONE` file, or a policy realtrain.py promoted
  (`best/` with its `VERSION`). A run still training
  (`*-sim3/` before its README) or `dev/` is only used when chosen by path.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path

SUFFIX = ".rl.pt"
MARKERS = ("README.md", "DONE")


def model_combo(model: Path) -> str:
    """The combo a model was trained for, from its file name."""
    name = Path(model).name
    return name[: -len(SUFFIX)] if name.endswith(SUFFIX) else Path(model).stem


def declared_combo(model: Path) -> str | None:
    """The combo its `.rl.json` names, if any."""
    rj = Path(model).with_name(model_combo(model) + ".rl.json")
    try:
        d = json.loads(rj.read_text())
    except (OSError, ValueError):
        return None
    v = d.get("combo") if isinstance(d, dict) else None  # rl.py writes it at the top ("args.combo" is the CLI filter)
    return v if isinstance(v, str) and v and v != "None" else None


def run_dir(model: Path, root: Path) -> Path | None:
    """The run folder: the first folder under `root` on the model's path."""
    try:
        rel = Path(model).resolve().relative_to(Path(root).resolve())
    except ValueError:
        return None
    return Path(root) / rel.parts[0] if len(rel.parts) > 1 else None


def finished(model: Path, root: Path) -> bool:
    """From a finished run, or a policy realtrain.py promoted (best/ with its VERSION)."""
    if Path(model).parent.name == "best" and (Path(model).parent / "VERSION").is_file():
        return True
    d = run_dir(model, root)
    return d is not None and any((d / m).is_file() for m in MARKERS)


def mismatch(model: Path, combo: str) -> str | None:
    """Why this model must not drive `combo`, or None."""
    mc = model_combo(model)
    if mc != combo:
        return f"the model {Path(model).name} is for {mc}, the game is at {combo}: pick a model for this game, track, layout and car"
    dc = declared_combo(model)
    if dc and dc != combo:
        return f"the model {Path(model).name} says it was trained on {dc}, the game is at {combo}"
    return None


@dataclass
class Choice:
    path: Path
    why: str  # one line for the log and the page


def select_model(root: Path, combo: str, chosen: Path | None = None) -> Choice:
    """The model to drive `combo` with; SystemExit with the reason when there is none."""
    if chosen is not None:
        bad = mismatch(chosen, combo)
        if bad:
            raise SystemExit(f"refusing: {bad}")
        if not Path(chosen).is_file():
            raise SystemExit(f"no model at {chosen}")
        state = "finished run" if finished(chosen, root) else "chosen by hand: not from a finished run"
        return Choice(Path(chosen), f"{chosen} ({state})")
    hits = [p for p in Path(root).rglob(f"{combo}{SUFFIX}") if p.is_file() and not mismatch(p, combo)]
    done = [p for p in hits if finished(p, root)]
    if not done:
        extra = f" ({len(hits)} in runs still in progress: choose one by hand to use it)" if hits else ""
        raise SystemExit(f"no finished model for {combo} under {root}{extra}: train one (ml/run_rl.sh) or choose one")
    best = max(done, key=lambda p: (p.stat().st_mtime, str(p)))
    return Choice(best, f"{best} (newest finished run for {combo})")
