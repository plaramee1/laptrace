# RL driver: learning from its own laps in the game (#98)

> **Experimental, off by default, not supported.** Letting the RL driver
> drive the car in the game is a research feature kept for development. It is
> not part of laptrace's supported features. Never use it online.
>
> It needs a server built with the `real-driver` feature, and
> `LAPTRACE_REAL_DRIVER=1` when run from a terminal: see
> [ml-driver-live.md](ml-driver-live.md) (#259).

`ml/laptrace_ml/realtrain.py` lets the RL driver drive **runs** in AC or EVO,
learn from them on the GPU (with the game closed, by default), and keep
whichever policy drove best.
Each run is one drive of `drive.py` — the same `--arm`, the same web switch,
the same stops (docs/ml-driver-live.md) — so everything that stops `drive.py`
stops a run.

This assumes the gamepad is already bound (the `laptrace RL` controls preset,
docs/ml-driver-live.md "Once: install and bind").

## What happens in a session

1. **Run** — the current policy drives until something stops it (you touch the
   wheel, off track, spin, Stop, the time is up…). Throttle off, full brake 1 s,
   everything released, as in drive.py.
2. **Log** — every step (what the policy saw, what it sent, what the game read
   back, where the car was) goes to
   `~/laptrace-ml/models/real/<date>/<combo>/runs/run-NNN.npz` (+ `.json`).
   laptrace records the lap(s) itself, as **RL driver** laps (see below).
3. **Judge** — a newly trained policy replaces the best only if it drove
   better in the game: a faster full lap; or, with no full lap to compare, no
   incident where the best had none and a better pace over the metres it drove
   (compared with your best lap at the same metres). If not, it is marked
   "drove worse" and the best drives next. A policy that drove worse never
   replaces one that drove better.
4. **Train** — about 3–8 minutes on the 3070 Ti: the lap simulator's car is
   corrected with everything the real runs showed (steering response, grip,
   throttle and brake strength), then the best policy is fine-tuned there
   (PPO). A new policy is only offered if it is faster in the corrected
   simulator.

   **By default this happens with the game closed** (`realtrain train`): the
   development PC froze three times on 2026-12-02 with GPU work and builds
   running beside a game, so the session does not train while the game runs. With
   `--train-in-game` it trains between runs instead (then the page's *Keep
   training* box switches it on and off, and the page says **Ready** when the
   next policy is trained) — try that only once the PC is known to be stable.

Run 1 drives the policy you start from (newest `<combo>.rl.pt`, today the
2026-12-02 one). Run 2 drives the first trained one, and so on. The promoted
best is also saved as `real/<date>/<combo>/best/<combo>.rl.pt`, so a plain
`drive live` afterwards uses it.

**The car is not reset for you.** After a stop it sits wherever it stopped, on
track or off. realtrain never drives it back and never restarts the session.

## Its laps never count as yours

Any lap during which the RL driver drove at all (up to 3 s after it stopped, the
brake hold) is stored as an **RL driver** lap (`source = 'ghost'`, tag
`rl-real`, with the policy version). It is never your PB, reference, ideal,
sim, progress, session or goal lap. A lap you drive after it stopped is yours
again from the next start line.

## Today, step by step

On the game PC. First time only, the venv needs nothing new beyond drive.py's. A
*round* is: a few runs in the game, then training with the game closed.

1. **Start the game**: Lime Rock MX5 (AC) or Kyalami 296 GT3 (EVO) — the combos
   with a model. **Practice session, alone.** Drive out of the pits on your own
   controls onto the racing line. It only takes over from a car **out of the
   pits, at 40 km/h or more, within 3 m of the line** (drive.py's start check);
   otherwise the run is refused and the panel stays Ready.
   Start `drive pad` before the game, as in docs/ml-driver-live.md, so the game
   sees the pad.
2. **Load the `laptrace RL` controls preset** (AC: pause menu → Controls; EVO:
   Options → Controls → profile). Hands off the wheel, feet off the pedals.
3. **Start realtrain** in a terminal:
   ```sh
   cd ~/laptrace/ml      # wherever this branch is checked out
   ~/laptrace-ml/venv/bin/python -m laptrace_ml.realtrain session --arm
   ```
   It prints the model it starts from and the wheel and pedals it watches, and
   sends to the `drive pad` daemon's pad (or makes its own if none runs, which a
   game already started will not see). Leave it running.
4. **Open the RL driver page** (System → RL driver, `http://localhost:8420/#/ml-driver`).
   The *Learning from real laps* panel says **Run 1: v0 (best) is ready**.
   Pick the session length (2–3 min is plenty), press **Arm RL driver**, click
   into the game within the 5 s countdown. Do not touch the wheel or pedals
   from the moment you press Arm: the rest position of your wheel is read
   during the countdown.
5. **Watch.** Grab the wheel any time to stop it.
6. **Between runs** (your part, every time):
   - Load **your own** controls preset (your wheel does nothing while
     `laptrace RL` is loaded; the virtual pad is at rest).
   - If the car is off or stuck: drive it back yourself, or ESC → *Back to
     pits* / restart the session, then drive out. If it is fine on track, just
     stop on the line.
   - Get back onto the racing line at 40 km/h or more (a straight is best),
     load `laptrace RL` again, hands off, and **Arm** when the panel says Ready
     (arm while rolling: the countdown is 5 s).
   2–3 runs of the same policy are plenty per round (each one is data).
7. **End the round**: Ctrl-C in the terminal (between runs; during a run it
   stops the run first, with the usual brake and release). **Quit the game
   completely.**
8. **Train** (game closed; it refuses to start while a game runs and stops if
   one starts):
   ```sh
   ~/laptrace-ml/venv/bin/python -m laptrace_ml.realtrain train \
       ~/laptrace-ml/models/real/$(date +%F)/<combo>
   ```
   (`<combo>` as printed by `session`, e.g.
   `ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup`.) 3–8 minutes; it prints
   the new candidate, or that nothing faster was found.
9. **Next round**: steps 1–7 again. The session resumes (same `state.json`)
   and run 1 of the round drives the new candidate; it is judged against the
   best after that run (or after a later one if the run was too short).

### The panel

| | |
|---|---|
| top line | what realtrain is doing: ready / driving / training, or not running |
| Runs, Best, Last stop | run count, the policy currently best with its best real lap, why the last run ended |
| Policy table | each version: where it came from (`v2 ← v1`), *best* / *on trial* / *drove worse* / *replaced*, its real laps (laptrace's recorded laps of that version, else realtrain's own line-to-line laps), pace vs your best lap over the same metres (+4 % = 4 % slower), runs and offs, its lap in the corrected simulator, and the verdict |
| Recent runs | per run: version, time and metres driven, full laps, why it stopped |
| Keep training | only with `--train-in-game`: off = no training, the best drives run after run |

## Options

| option | default | |
|---|---|---|
| `--max-s` | 180 | hard limit of one run, seconds (the page's session length also applies) |
| `--updates` / `--minutes` | 150 / 8 | PPO per new policy; at most this long |
| `--train-in-game` | off | train between runs while the game runs (see Train above) |
| `--no-train` | | never train, not even with `--train-in-game` |
| `--model`, `--data`, `--combo` | newest | as drive.py |
| `--steer-scale`, `--touch-pct` | 1.0 / 4 % | as drive.py |
| `--wait-s` | 1800 | give up when nobody arms for this long |

`python -m laptrace_ml.realtrain status ~/laptrace-ml/models/real/<date>/<combo>`
prints the versions and runs.

## Expectations

- The first runs may well go off: the policy has only ever driven the
  simulator's car. That is the point of the loop — each off is data — but it
  means **you** fetch the car each time.
- A run that ends early because you touched the wheel is not held against a
  policy (only off track, spin, yaw, a crash or stale telemetry count as an
  incident). A trial shorter than 200 m with no incident is not judged: that
  policy drives again.
- Full laps take a 2+ minute run; until a policy completes one, it is judged on
  pace and incidents.

## How it learns, and why this way

A few minutes of driving is a few thousand steps. That is enough to pin down a
handful of numbers about the real car, not to learn its dynamics or a better
policy from scratch:

- **Correct the simulator, not the policy.** From all real steps so far:
  the steering gain and bias (env.py's own identification: replay the real
  steering from the real state for 1.5 s and match where the real car went),
  throttle and brake strength (real acceleration against the model's where the
  car is not cornering hard), and grip (how much the real car turned where the
  policy asked for more than the model allows). Each is pulled toward 1 by how
  little data supports it.
- **Check it against the last off.** Grip is the least certain number and an
  off the most telling fact: the policy that went off is driven again in the
  corrected simulator from the same state, with the grip scaled from +12 % to
  −15 %, and the most grip with which it goes off within 150 m of the real off
  is kept. A simulator kinder than that is wrong; a harsher one would teach it
  to crawl.
- **Then PPO in the corrected simulator** with 3 % less grip than that (an
  off costs a run and you a walk, a few tenths cost nothing), starting from the
  best policy and anchored to it, keeping the policy with the best simulated
  lap. Training uses 2 CPU threads and the 3070 Ti, since the game is running
  beside it.

A neural residual on the dynamics would overfit so little data and PPO would
exploit its errors; RL on the real transitions alone would not move a policy;
cloning its own good real segments only teaches it what it already does.

Tested without a game (`ml/tests/test_realtrain.py`): the whole loop, using
drive.py's Session and stops, against a toy ring car, and against the lap
simulator with a changed car (steering 0.85×, grip 0.9×, brakes 0.85×) as the
"game": the correction finds the change and the loop's best real lap improves
over a few runs. `python -m laptrace_ml.realtrain fake --combo <combo>` runs
that last one by hand (results under `~/laptrace-ml/mlreal-fake/`, outside
`models` so `drive.py` never picks a policy trained for a fake car).

Server: `crates/server/src/mlreal.rs` (`GET /api/mlreal`,
`POST /api/mlreal/status`, `POST /api/mlreal/keep`). Page: `web/src/mlreal.ts`.
