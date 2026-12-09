"""How far one night generation's learning is (nightlearn.py), for the ML driver page's progress bar.

nightlearn.py runs for ~20 minutes with AC closed; the page should say where it is and
how long is left, from real step counts where there are some:

- **wait**: for a free GPU (no estimate: it waits for another job).
- **prepare**: copy the database, replay your laps, fit the simulated car (sysid).
  No step count: its estimate is the last generation's time.
- **eval_before**: the parent policy in the corrected car (finetune_real.evaluate).
- **train**: PPO, `update k of N` from rl.ppo's own log lines, stopped by the
  `--minutes` budget too: done = the larger of k/N and elapsed/budget.
- **eval_after**: the new policy in the corrected car, the data, the verdict.

`Progress` writes `<gen dir>/progress.json` (atomically) at each stage and each
logged update; the server (crates/server/src/mlprogress.rs) reads it while the
loop is learning and moves the clock on between writes. `timing` (seconds per
stage) goes into cycle.json, so the next generation's estimates are this one's.
"""

from __future__ import annotations

import json
import re
import time
from pathlib import Path

FILE = "progress.json"
# The stages that take time, in order (wait is not counted: it has no estimate).
STAGES = ("prepare", "eval_before", "train", "eval_after")
LABELS = dict(wait="Waiting for a free GPU", prepare="Fitting the simulated car to the real one", eval_before="Testing the current model in the sim",
              train="Training", eval_after="Testing the new model in the sim")
# Before any generation has timings: what Lime Rock's took on the 3070 (2026-12-06/07, gen-007..027).
DEFAULTS = dict(prepare=130.0, eval_before=120.0, eval_after=120.0)
# rl.ppo evaluates the parent (update 0, ~30 s on the 5070 Ti) before its --minutes clock starts, and stops at
# the first update past the budget (~3.5 s each): measured 2026-12-07, update 0 at +32 s, time limit +190 s of 180.
UPDATE0_S = 35.0
TRAIN_OVER_S = 10.0

UPDATE_RE = re.compile(r"^\s*update (\d+):")
LIMIT_RE = re.compile(r"^\s*time limit after (\d+) updates")


def estimates(gen_dir: Path, minutes: float) -> dict:
    """Seconds per stage for a new generation in `gen_dir`: the newest sibling generation's `timing`,
    else what its older cycle.json says (sysid_seconds, train_seconds, seconds), else DEFAULTS."""
    est = dict(DEFAULTS, train=minutes * 60.0 + UPDATE0_S + TRAIN_OVER_S)
    sibs = []
    parent = Path(gen_dir).parent
    if parent.is_dir():
        for p in parent.glob("*/cycle.json"):
            if p.parent == Path(gen_dir):
                continue
            try:
                sibs.append((p.stat().st_mtime, json.loads(p.read_text())))
            except (OSError, ValueError):
                continue
    for _, c in sorted(sibs, key=lambda x: x[0], reverse=True):
        if c.get("status") != "trained":
            continue
        t = c.get("timing")
        if isinstance(t, dict) and all(isinstance(t.get(k), (int, float)) for k in ("prepare", "eval_before", "eval_after")):
            return dict(est, prepare=float(t["prepare"]), eval_before=float(t["eval_before"]), eval_after=float(t["eval_after"]))
        sy, tr, tot = c.get("sysid_seconds"), c.get("train_seconds"), c.get("seconds")
        if all(isinstance(x, (int, float)) for x in (sy, tr, tot)) and tot > sy + tr:
            rest = (tot - sy - tr) / 2  # the two evaluations, about equal
            return dict(est, prepare=float(sy), eval_before=rest, eval_after=rest)
    return est


class Progress:
    """One generation's learning progress, written to `<out>/progress.json`."""

    def __init__(self, out: Path | None, est: dict, updates: int = 0, minutes: float = 0.0, clock=time.time):
        self.out = Path(out) if out is not None else None
        self.est = dict(est)
        self.updates = int(updates)
        self.budget_s = float(minutes) * 60.0
        self.clock = clock
        self.t0 = clock()
        self.stage = None
        self.stage_t0 = self.t0
        self.done = 0  # updates done (train)
        self.budget_t0 = None  # rl.ppo's own clock for --minutes starts after its update-0 evaluation
        self.took: dict[str, float] = {}

    # ------------------------------------------------------------ stages

    def enter(self, stage: str):
        now = self.clock()
        if self.stage is not None and self.stage != stage:
            self.took[self.stage] = self.took.get(self.stage, 0.0) + (now - self.stage_t0)
        if self.stage != stage:
            self.stage, self.stage_t0 = stage, now
            if stage == "train":
                self.done, self.budget_t0 = 0, None
        self.write()

    def step(self, done: int):
        """`done` updates of PPO (rl.ppo logs one line every eval_every updates)."""
        if self.stage != "train":
            self.enter("train")
        self.done = max(self.done, int(done))
        self.write()

    def end(self) -> dict:
        """The seconds each stage took (cycle.json's `timing`)."""
        if self.stage is not None:
            self.took[self.stage] = self.took.get(self.stage, 0.0) + (self.clock() - self.stage_t0)
            self.stage = None
        return {k: round(v, 1) for k, v in self.took.items()}

    def watch(self, log):
        """`log` that also moves the stages on from finetune_real's and rl.ppo's own lines."""

        def wrapped(msg, *a, **kw):
            line = str(msg)
            m = UPDATE_RE.match(line)
            lim = LIMIT_RE.match(line)
            if m and self.stage in ("eval_before", "train"):
                k = int(m.group(1))
                if k == 0:
                    self.enter("train")  # rl.ppo's first evaluation: its --minutes clock starts now
                    self.budget_t0 = self.clock()
                    self.write()
                else:
                    self.step(k)
                    if self.updates and k >= self.updates:
                        self.enter("eval_after")
            elif lim and self.stage == "train":
                self.step(int(lim.group(1)))
                self.enter("eval_after")
            elif ": sim3 policy, corrected car" in line and self.stage == "eval_before":
                self.enter("train")
            return log(msg, *a, **kw)

        return wrapped

    # ------------------------------------------------------------ the numbers

    def _budget_el(self, now: float) -> float:
        return now - (self.budget_t0 if self.budget_t0 is not None else self.stage_t0)

    def stage_left(self, now: float) -> float | None:
        """Seconds left in the current stage (None: waiting, unknown)."""
        el = now - self.stage_t0
        if self.stage == "wait" or self.stage is None:
            return None
        if self.stage == "train":
            left = []
            if self.budget_s > 0:
                before = UPDATE0_S if self.budget_t0 is None else 0.0  # update 0 still to come
                left.append(self.budget_s + TRAIN_OVER_S + before - self._budget_el(now))
            if self.updates and self.done > 0:
                bel = self._budget_el(now)
                left.append((self.updates - self.done) * bel / self.done + TRAIN_OVER_S)
            return max(0.0, min(left) if left else self.est["train"] - el)
        return max(0.0, self.est.get(self.stage, 0.0) - el)

    def stage_frac(self, now: float) -> float | None:
        el = now - self.stage_t0
        if self.stage == "train":
            f = [self.done / self.updates if self.updates else 0.0]
            if self.budget_s > 0:
                f.append(self._budget_el(now) / self.budget_s)
            return min(1.0, max(f))
        e = self.est.get(self.stage or "", 0.0)
        return None if self.stage in (None, "wait") or e <= 0 else min(1.0, el / e)

    def snapshot(self, now: float | None = None) -> dict:
        now = self.clock() if now is None else now
        st = self.stage or "wait"
        el_stage = now - self.stage_t0
        left = self.stage_left(now)
        later = STAGES[STAGES.index(st) + 1:] if st in STAGES else STAGES
        eta = None if left is None else left + sum(self.est[k] for k in later)
        spent = sum(v for k, v in self.took.items() if k in STAGES) + (el_stage if st in STAGES else 0.0)
        frac = None if eta is None else (spent / (spent + eta) if spent + eta > 0 else 0.0)
        snap = dict(v=1, stage=st, label=LABELS.get(st, st), stage_index=STAGES.index(st) if st in STAGES else -1, stages=list(STAGES),
                    stage_frac=self.stage_frac(now), frac=frac, eta_s=None if eta is None else round(eta, 1), elapsed_s=round(now - self.t0, 1),
                    at_s=round(now, 3))
        if st == "train":
            snap.update(done=self.done, total=self.updates, unit="updates", budget_s=self.budget_s, stage_elapsed_s=round(el_stage, 1))
        return snap

    def write(self):
        if self.out is None:
            return
        try:
            self.out.mkdir(parents=True, exist_ok=True)
            tmp = self.out / (FILE + ".part")
            tmp.write_text(json.dumps(self.snapshot()))
            tmp.replace(self.out / FILE)
        except OSError:
            pass  # the bar is a nicety: never fail a generation for it
