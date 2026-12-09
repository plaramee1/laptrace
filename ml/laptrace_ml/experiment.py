"""A training experiment's runs, for the RL driver page's Learning tab (#405).

Sweeps and other runs outside the night loop write one file per run,
`<models>/experiments/<experiment>/<run>.json`, rewritten (atomically) at each
evaluation; the server lists them (crates/server/src/mlexp.rs) and the page
charts them (web/src/mlexp.ts):

    {"experiment", "run", "title", "config": {...}, "status": "running" | "done" | "failed",
     "started_s", "updated_s", "update", "total",
     "points": [{"update", "secs", "lap_s", "dist_m", "rand_finished", "rand_cars"}],
     "best": {"update", "lap_s"} | null, "note"}

`lap_s` is the nominal car's lap in the sim (None: it went off, `dist_m` is how far).
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path



def root(models: Path | None = None) -> Path:
    """`<models>/experiments`: the models root is the server's (its ML settings), given here or in LAPTRACE_MODELS."""
    m = models or os.environ.get("LAPTRACE_MODELS")
    if not m:
        raise SystemExit("experiment: no models root (pass --models or set LAPTRACE_MODELS to the server's models folder)")
    return Path(m) / "experiments"


class Recorder:
    """One run of an experiment; `point(h)` takes rl.ppo's history rows."""

    def __init__(self, experiment: str, run: str, config: dict | None = None, total: int | None = None, title: str = "", models: Path | None = None):
        self.path = root(models) / experiment / f"{run}.json"
        self.path.parent.mkdir(parents=True, exist_ok=True)
        now = time.time()
        self.d = dict(experiment=experiment, run=run, title=title, config=config or {}, status="running", started_s=now, updated_s=now,
                      update=0, total=total, points=[], best=None, note=None)
        self._write()

    def _write(self):
        self.d["updated_s"] = time.time()
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps(self.d, default=float))
        os.replace(tmp, self.path)

    def point(self, h: dict):
        p = dict(update=int(h.get("update", 0)), secs=float(h.get("secs") or 0.0), lap_s=h.get("lap_s"), dist_m=h.get("dist"),
                 rand_finished=h.get("rand_finished"), rand_cars=h.get("rand_cars"))
        self.d["points"].append(p)
        self.d["update"] = p["update"]
        self._write()

    def done(self, best: dict | None = None, note: str | None = None, failed: bool = False):
        self.d["status"] = "failed" if failed else "done"
        if best is not None:
            self.d["best"] = dict(update=best.get("update"), lap_s=best.get("lap_s"))
        self.d["note"] = note
        self._write()
