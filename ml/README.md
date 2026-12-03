# ml/ — ML driver experiments (#98)

Phase 1: **offline imitation**. Small networks learn to predict the driver's
steering, throttle and brake from what the car is doing and the track ahead,
and are checked on laps they never saw.

Phase 3: **reinforcement learning in the lap simulator**. The phase-1 GRU
drives a car built from simlap's learnt limits, and PPO makes it faster
without letting it exceed them. See [Phase 3](#phase-3--rl-in-the-lap-simulator).

Phase 2: **the policy drives the real car** through a virtual gamepad
(`laptrace_ml/drive.py`), only when started with `--arm` and armed from the
web page, with every stop trigger listed in
[docs/ml-driver-live.md](../docs/ml-driver-live.md). Nothing else here talks
to the game. Experimental and off by default (#259): no pad is made unless
`LAPTRACE_REAL_DRIVER=1` (`laptrace_ml/realdriver.py`), which the server
sets only when built with `--features real-driver`.

Reports: phase 1 [reports/2026-12-01/report.md](reports/2026-12-01/report.md),
phase 3 [reports/2026-12-01-rl/report.md](reports/2026-12-01-rl/report.md).

## What it does

1. **Dataset** (`laptrace_ml/data.py`). Copies the laps of the 3 track/car
   combos with the most timed player laps out of a *copy* of `laptrace.db`,
   decodes the samples (`recorder::FIELDS`: 12 f32 per sample, deflate after
   `LZ1\0`) and resamples them to 30 Hz. Each sample is put on the track's
   reference line — the centre of `GET /api/track-edges` (AC: the game's
   `fast_lane.ai`; EVO: the server's line from driven laps), falling back to
   the mean of the laps' own paths.
   - inputs: speed, offset from the line (m, + = left), heading against the
     line, and the line's curvature every 10 m over the next 200 m
   - targets: steer, gas, brake
2. **Training** (`laptrace_ml/train.py`), per combo, on the RTX 3070 Ti
   (picked by name; the 5070 Ti runs ComfyUI and Laya and is never used):
   - `mlp`: the current sample, 2×128 hidden, ~20k parameters
   - `gru`: the last second (30 steps), ~43k parameters
   - `lookup`: no model — the training laps' average input at the same 5 m of
     track. The bar a network has to clear.
   Split by recording order: laps with k % 5 == 2 are test (never seen), the
   first k % 5 == 4 is validation (early stopping), the rest train. Each
   network trains in seconds; one inference step takes ~0.2 ms.
3. **Evaluation** (`laptrace_ml/evaluate.py`), open loop on the test laps:
   overall and per-corner input error, and predicted vs actual braking points.
   Writes `reports/<name>/report.md`, PNG plots and `metrics.json`.

## Run it (on the PC running the game)

```sh
# once: the venv (Python 3.12, torch with CUDA)
uv venv --python 3.12 ~/laptrace-ml/venv
VIRTUAL_ENV=~/laptrace-ml/venv uv pip install -r ml/requirements.txt \
  --index-url https://download.pytorch.org/whl/cu128 --extra-index-url https://pypi.org/simple

# everything: DB copy -> dataset -> train (3 seeds) -> report
ml/run.sh 2026-12-01
```

`run.sh` copies `~/.local/share/laptrace/laptrace.db` to `/tmp/laptrace-ml.db`
through SQLite's backup API with the source opened read-only, and only ever
reads the live server (`GET /api/track-edges`). Work files go to
`/tmp/laptrace-ml` (`WORK=`); `GPU=cpu` trains without CUDA; `SEEDS=1` for a
quick run. The steps one by one, from `ml/`:

```sh
PY=~/laptrace-ml/venv/bin/python
$PY -m laptrace_ml.data --db /tmp/laptrace-ml.db --out /tmp/laptrace-ml/data   # --combos N, --no-edges
$PY -m laptrace_ml.train --data /tmp/laptrace-ml/data --out /tmp/laptrace-ml/runs/seed0 --seed 0
$PY -m laptrace_ml.evaluate --data /tmp/laptrace-ml/data --runs /tmp/laptrace-ml/runs/seed0 --name test
```

Model checkpoints (`*.pt`, with their input normalisation) stay in the work
directory; they are not committed.

## Phase 3 — RL in the lap simulator

1. **simlap port** (`laptrace_ml/simlap.py`): `crates/server/src/simlap.rs`
   line by line in float32 — resample, smoothing, curvature, the envelope
   (`learn`), `speed_profile`, `simulate` and `compute` (which laps, which line,
   the faster sim kept). `laptrace_ml/check_simlap.py` runs it on the DB copy
   and compares with the Rust through the server's `GET /api/laps/{id}/sim` and
   `/sim/samples` (read only): laps used, line, envelope tables, lap time and
   the speed at every point. On 2026-12-01 they agreed to the millisecond and
   1e-5 km/h on all three combos.
2. **Environment** (`laptrace_ml/env.py`): simlap takes no inputs, so the same
   envelope drives a point mass on the reference line, batched on the GPU at
   30 Hz. Steering becomes path curvature through a map identified from
   the driver's laps (replaying his steering from his state for 1.5 s); pedals
   give the envelope's forward/braking acceleration; the friction ellipse
   caps the combined demand, and asking for more than it gives a little less
   (a tyre past its peak slides). Off = centre more than 0.75 m past an edge,
   or a spin. Observations are exactly the phase-1 inputs. `TrackingDriver`, a
   hand-written line follower chasing simlap's speeds, checks the environment
   against simlap on the same line.
3. **PPO** (`laptrace_ml/rl.py`): the actor starts as the phase-1 GRU (its raw
   outputs are the action means), a separate critic; 512 cars drive 15 s
   stints from random points of the driver's laps, rewarded for metres gained
   and penalised for an off. Critic warm-up, a small pull toward the
   imitation's inputs, and the policy with the best deterministic lap is kept.
   15-25 minutes per combo on the 3070 Ti (1000 updates).
4. **Report** (`laptrace_ml/report_rl.py`): lap times (imitation, RL,
   the driver's best, simlap's ideal), per-corner time and what RL does
   differently (braking point, slowest speed, apex, exit), and the limits
   check. A `notes.md` beside the report is inserted as its findings.

```sh
ml/run_rl.sh 2026-12-01-rl     # DB copy -> dataset -> imitation -> port check -> PPO -> report
```

Same environment variables as `run.sh`, plus `UPDATES` (default 1000) and
`MINUTES` (per combo, default 25). Checkpoints (`*.rl.pt`) stay in `$WORK/rl`,
with the best evaluated lap (`*.best_traj.npz`) and the run that got furthest
(`*.longest_traj.npz`, the DNF case) beside them.

**Keep runs out of `/tmp`** (the first phase-3 checkpoints were lost there):

```sh
D=~/laptrace-ml/models/$(date +%F)
DB_COPY=$D/laptrace-copy.db WORK=$D/work ml/run_rl.sh $(date +%F)-rl
```

**Every other combo** (`ml/run_more.sh [name]`): trains each combo with at
least `MIN_VALID` (6) valid player laps that has no model in `HAVE` (default
`~/laptrace-ml/models/2026-12-02`), plus any combo named in `EXTRA`, one at a
time and resumable, and builds pit-exit paths and ghosts for them, into
`~/laptrace-ml/models/<name>/` (`selection.json` says why each combo was or
was not trained). It waits for another training on the same GPU; `GPU=5070`
runs beside a 3070 job. First run: [reports/2026-12-02-more](reports/2026-12-02-more/report.md).

## Ghosts — watch the RL lap in laptrace

`laptrace_ml/export_ghost.py` drives a saved policy again (deterministic: it
reproduces the training's evaluation lap to the millisecond), cuts one flying
lap from start line to start line, and writes it in laptrace's own sample shape
(`t_ms, pos, speed_kmh, gas, brake, steer, gear, rpm, x, y, z`). A policy that
never completes a lap is exported up to the off, marked `dnf`.

```sh
$PY -m laptrace_ml.export_ghost --models ~/laptrace-ml/models/2026-12-02   # -> <models>/ghosts/*.ghost.json
cargo run -p laptrace-server --example import_ghost -- <models>/ghosts/*.ghost.json   # --server http://localhost:8420
```

The server (`POST /api/ghosts`, `crates/server/src/ghost.rs`) stores it as a lap
with source `ghost`, labelled "RL driver", plus a row in the `ghosts` table
naming the policy. It opens in the normal compare view (map, road-scale view,
traces, replay); the lap list's **Watch** link plays it against your best.
It never counts as your PB, reference, ideal, sim, progress or sessions.
Its lap time is the flying lap's, which differs a little from the report's
evaluation lap (that one starts on a straight at your speed).

## Setup suggestions from the simulated car (#248)

`laptrace_ml/setupsweep.py` changes one setup part the sim3 car models at a
time — brake bias, mechanical balance (springs/bars, as rear grip and
cornering stiffness), downforce on cars with a wing (assumed grip and drag per
step), tyre grip (what pressures are worth, never a direction) — and laps each
with the sim3 policy on the nominal car plus 12 held-out randomised cars
(paired), the line follower, and simlap's optimal lap where the limits move.
A change is suggested only past max(0.1 s, 3 × the noise floor) with medium or
high confidence. It writes `<out>/<combo>.json`, which the server serves
(`/api/setupsim`, `crates/server/src/setupsim.rs`; folder
`LAPTRACE_SETUPSIM_DIR`, default `setupsim/` in the ML models folder) and the
Setups page shows under "Ideas from the simulated car" (`#/setupsim`). It
never writes a setup. Stops if a game starts (checked before every batch).

```sh
$PY -m laptrace_ml.setupsweep --run <sim3 run dir> --out <models>/setupsim --combo evo-kyalami-gp-ferrari_296_gt3
$PY -m laptrace_ml.setupsweep --out <models>/setupsim --report reports/2026-12-03-setupsweep   # report.md from the sweeps in --out
```

First run: [reports/2026-12-03-setupsweep](reports/2026-12-03-setupsweep/report.md).

## Sim-to-real from shadow laps (#249)

`laptrace_ml/sysid.py` fits the sim3 car to what the real car did in shadow logs
(`shadow.py`, live sessions or replays of recorded laps). Each 1.5 s window is driven
again through the whole sim3 car from the real state, with the real steer, gas and
brake. The fit adjusts the steering response (G, bias, tyre stiffness, dead time,
column lag, relaxation) and the envelope's throttle, brake, coasting and grip
(grip never above 1) so that the replay matches the real offset, path yaw rate and
speed. It reports the error before and after on held-out laps: laps the policy's
dataset never saw, else every fourth lap.
`laptrace_ml/finetune_real.py` then runs PPO from the sim3 policy in the corrected car.
It keeps the new policy as `<combo>.rl.pt` only if that policy laps the corrected car
faster and finishes at least as many randomised cars; otherwise it is saved as
`<combo>.rejected.pt`.

```sh
D=<models dir>/$(date +%F)-sim2real ml/run_sim2real.sh   # shadow -> sysid -> fine-tune -> report/report.md
```

The run gets its own dated directory and overwrites nothing. It waits while a game
runs or another job uses the same GPU. drive.py picks its models automatically only
once the run is marked finished: `FINISH=1`, or copy `report/report.md` to `README.md`.
