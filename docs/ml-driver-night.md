# RL driver: night training

> Experimental, behind the **real-driver** feature, like everything in
> [ml-driver-live.md](ml-driver-live.md). AC only (Hotlap start,
> [ml-driver-ac.md](ml-driver-ac.md)). Never online.

**RL driver → Setup → Night training.** Off by default. Inside its hours
(default 01:00–07:00) and with no game running that it did not start, the
server (`crates/server/src/mlnight.rs`) starts AC in a Hotlap, lets the RL
driver drive, and after every off, missed launch or lost telemetry quits AC
and starts it again. Any wheel or pedal input, Stop, or AC losing focus ends
the night. It switches AC to the `laptrace RL` controls itself and puts yours
back when the night ends.

## Restart in AC instead of relaunching it (2026-12-06)

Asked for while watching the loop: "something faster could be to respawn instead of
reloading the whole game". Each episode was ~15 s of driving and ~45 s of
quitting AC and starting it again through Steam and CM.

Now (`crates/server/src/mlrespawn.rs`), after an off, a spin or a missed
launch, with AC still up and telemetry fine, the loop:

1. presses **Restart session** through the virtual pad: the right stick's
   click, which the `laptrace RL` preset binds to CSP's "Restart session"
   hotkey (`controls.ini` `[__CM_RESET_SESSION] XBOXBUTTON=RTHUMB_PRESS`,
   [ml-driver-ac.md](ml-driver-ac.md));
2. waits for the car back where the Hotlap put it when AC started (the
   spawn, read from telemetry at that first arm): within 5 m, under 2 km/h;
3. arms the driver again (the launch onto the line, as after a start).

It **relaunches AC as before** when:

- the car is not back within **15 s** (twice in a row: only relaunches for
  the rest of the night);
- the episode ended on lost telemetry, a failed start or no take-over (an AC
  that may be broken), or no spawn is known;
- the car never moved after an in-game restart (CSP could hold it on the
  start menu): a relaunch instead of ending the night, and only relaunches
  for the rest of it. After a relaunch, that stop still ends the night;
- every **N in-game restarts** in a row (setting `relaunch_every`, default
  20; 0 = never), to clear whatever drifts in a long-running AC;
- in-game restarts are turned off (setting `respawn`, default on).

Every episode row says how its start was reached (`reset`: `launch`,
`relaunch`, `fallback`, `scheduled`, `in_game`, `drive_on`) and how long that
took (`reset_ms`: from the previous episode's end to the arm). The Runs tab
shows it per episode (*Start*) and as "Back on track: 4.5 s restarting in AC
(12) · 46 s relaunching AC (3)"; the export has both columns.

Settings (`PUT /api/mlnight/settings`): `respawn` (default true),
`relaunch_every` (0–1000, default 20). The pad daemon's button mask gained
bits 16–512 (LB, RB, Back, Start, left/right stick click: drive.py
`PAD_BUTTONS`); 512 is the restart.

**Measured on the game PC** (Lime Rock MX-5 Cup Hotlap, the night of
2026-12-06, 19 relaunches): from an episode's end to the next arm, median
**44.9 s** (43.5–62.0); start to start 60.1 s, of which ~15 s driving.
In-game: see the PR.

## Phase 2: vary, learn, prove (2026-12-06)

Phase 1 drove one deterministic policy from the same start: on 2026-12-06
(14:19–16:00, Lime Rock MX-5 Cup, model `2026-12-03-sim2real`) all 51
episodes ran off the left edge at ~70 m, identically. Now
(`crates/server/src/mlgen.rs`, `ml/laptrace_ml/explore.py`,
`ml/laptrace_ml/nightlearn.py`):

1. **Every attempt varies.** Per episode the server draws a seed and passes
   `--explore-seed S --explore-temp T --handover-kmh K` to `drive live`
   (night loop only; a drive from the page never explores):
   - a slow, correlated drift (Ornstein-Uhlenbeck, 0.6 s) on the policy's
     outputs: ±0.02 steering and ±0.5 in the pedals' logit space at ×1;
   - the launch hands over to the policy at 40–55 km/h instead of always 40.

   The seed, ×, and hand-over speed are stored with the episode (Runs tab:
   *Variation*) and in the drive log's header (`explore`), so any attempt can
   be driven again exactly. ×0 turns it off.
2. **Learning between episodes.** After *learn every* N driven episodes of
   the current generation (default 10), it quits AC and runs
   `python -m laptrace_ml.nightlearn cycle` with AC closed:
   - waits until no game runs and the target GPU is free (another compute
     process holding 300 MB or more of it, or less than 3 GB free: e.g. an
     Ollama benchmark), up to 30 min;
   - copies the database (SQLite backup, read-only);
   - **sysid.py** fits the generation's simulated car to what the real car
     did in the night's drive logs (kept in `<models>/night/<combo>/logs/`,
     the runs folder keeps only 50);
   - **finetune_real.py** trains from the current generation in the
     corrected car; its rule (faster in the corrected car, as many randomised
     cars finished) decides whether there is a candidate.

   On the GPU picked in the settings (default 3070, as finetune_real's
   `--gpu`), nice 19, idle I/O; it stops at once if a game starts, and the
   night's stops (hours over, turned off, a game) stop it too.
3. **A/B in the game.** A candidate drives *K* episodes (default 5) with the
   same seeds, × and hand-over speeds as the champion's last K. It is
   **promoted only if it gets further on average**; when both are within
   5 m (or 5 %), only if its laps are faster. Otherwise it is rejected and the
   champion drives on.
4. **Every generation is kept** in its own folder,
   `<models>/night/<combo>/gen-NNN/` (finetune_real's layout: `work/rl`,
   `work/data`, `sysid`, `cycle.json`). The base model's run is only read.
   The card's generation table has **Drive** on the base and every promoted
   generation: that one drives from the next episode (a rollback). Automatic
   model choice never picks a `night/` model (the page's model list shows
   them for picking by hand).
5. **Shown**: the card says which generation drives, a trial's progress and
   when it learns next; the Runs tab colours the distance chart by
   generation (★ = A/B episodes) and lists the generations with their A/B.
   *Last night* and the ntfy push read e.g. `started 01:02, 37 episodes,
   gen 0→3, best 70 m → 410 m, ended: training hours are over`.

The speed-governor curriculum is **not** used: it hurt the MX-5.

### First cycle from real episodes (2026-12-06, game PC, AC closed)

From the day's phase-1 night episodes (43 drive logs, Lime Rock MX-5 Cup,
parent `2026-12-03-sim2real`), `nightlearn cycle` on the 3070 Ti:

| step | result |
|---|---|
| sysid | 162 / 54 windows (train / held out, every 4th episode); held-out error offset 0.29 → 0.19 m, speed 5.6 → 4.1 km/h; throttle ×1.25, coasting ×0.58, grip ×0.87 |
| parent in the corrected car | goes off at 531 m (in the real car: ~70 m) |
| fine-tune, 16 min | reaches 1599 m; neither laps the corrected car, so finetune_real alone rejects it; the night rule takes it: **candidate** |
| offline A/B, same 10 seeded variations in the corrected car | gen 0: 142–513 m, mean 280 m; gen 1: 98–1953 m, mean 512 m |

The A/B in the game (the candidate driving the champion's last 5
variations in AC) needs a night with AC: not run yet.

Settings (`PUT /api/mlnight/settings`): `explore` (0–3, default 1),
`learn_every` (0 = never, default 10), `ab_episodes` (1–20, default 5),
`learn_minutes` (3–60, default 15), `gpu` (default `3070`).
`POST /api/mlnight/champion {gen}` drives generation N. State: setting
`mlnight_gens`; episodes table `mlnight_episodes` gained `gen`, `seed`,
`temp`, `handover_kmh`, `trial`.

A learning model needs finetune_real's layout: `<run>/work/rl/<combo>.rl.pt`
with `<run>/work/data` (the sim3 dataset with `<combo>.dyn.json`). Another
model still drives (with variation) but does not learn; the card says so.

By hand: `python -m laptrace_ml.nightlearn cycle --parent-run RUN --out DIR
--logs DIR --combo C [--gpu 3070] [--minutes 15]`;
`python -m laptrace_ml.nightlearn gpu` says whether the GPU is free.

## Why it went off at ~70 m, and learning from your laps (2026-12-06)

**Finding.** Every AC episode (phase 1 and 2) was handed over at 40-55 km/h
near metre 1685 of the line and left the left edge 1-1.5 s later, the
policy's steering never more than a few hundredths. It is **not** an
observation mismatch: replaying the logged frames through drive.py's
`Observer` and the policy reproduces the logged steering (the same inputs),
and those inputs are the training ones (offset + = left, the driven path's
heading within 0.01 rad of data.py's, speed in m/s, the curvature ahead
signed as data.py does; `ml/tests/test_nightseed.py` checks all of it on a
real logged episode). The cause is the **hand-over state**: the policy only
ever trained from your laps' states, and at Lime Rock all 16,236 of those
start at 89 km/h or faster (419 within 60 m of the hand-over point, at
126-151 km/h). In the corrected sim car, from the hand-over point on the
line, the same policy:

| hand-over speed | in the sim |
|---|---|
| 40 km/h | off after 67 m (AC, phase 1 at 40 km/h: ~67-70 m) |
| 52 km/h | off after 39 m, steering -0.002..-0.006 |
| 70 km/h | off after 20 m |
| 90, 110, 130 km/h | still on the road after 600 m |

The policy never learnt to drive slowly there; the sim car drifts out at the
same place as AC's does. (Exploration at ×3 adds ±0.06 of steering drift on
top, which makes it go sooner, not the cause: phase 1 had none.)

**Frame by frame** (episode `20261206T230309`, hand-over at 51.7 km/h, off
1.55 s later; drive.py's observation from the logged frames against
`env.LapEnv.obs()` at the same station, offset, heading and speed — the sim's
own line is the policy's line, point for point):

| t after hand-over | offset AC / sim | heading AC / sim | speed m/s (z) | your laps here | policy steer |
|---|---|---|---|---|---|
| 0.00 s | −0.015 / −0.015 | +0.008 / +0.001 | 14.45 (−2.78) | 138 km/h | +0.001 |
| 0.53 s | +0.013 / +0.013 | +0.007 / +0.013 | 15.78 (−2.62) | 139 km/h | −0.035 |
| 0.79 s | +0.165 / +0.165 | +0.051 / +0.060 | 16.24 (−2.57) | 140 km/h | −0.043 |
| 0.99 s | +0.399 / +0.399 | +0.083 / +0.091 | 16.50 (−2.53) | 141 km/h | −0.094 |
| 1.25 s | +0.952 / +0.952 | +0.157 / +0.158 | 16.69 (−2.51) | 141 km/h | +0.005 |
| 1.52 s | +1.673 / +1.673 | +0.157 / +0.149 | 17.15 (−2.46) | 141 km/h | +0.028 |

| input | verdict |
|---|---|
| offset (sign, reference) | same: + = driver's left, from the dataset's line (`ref_p`); identical to 1e-6 m. It left by the left edge with the offset positive |
| heading | same definition (direction of the driven path vs the line); live looks 2 frames back, training is centred: 0.005 rad apart on average, 0.018 at most |
| curvature ahead | identical (20 points every 10 m, + = left; a gentle right-hand bend, −0.0008 1/m) |
| speed units | m/s in both; but 14.5-17 m/s is 2.5-2.8 sd below the training mean (37.6 ± 8.3 m/s): your laps pass here at 138-141 km/h |
| 1 s history at hand-over | the hand-over frame repeated 30 times, as env.reset does; the launch is not in it |

Steer is + = right in this data (your mean is +0.02 on a clockwise track).
Over the 42 night episodes the policy's own steering in the first second
(the night's exploration noise taken out) runs from +0.13 at a 40 km/h
hand-over to −0.10 at 54 km/h, at the same place: it steers left from just
right of the line, keeps steering left past it until the heading is
~0.15 rad, and turns right only at ~+1.3 m. In AC the first second is also
blended with the launch's steering (`HANDOVER_S`), so the game gets about a
third of it; the sim has no blend. Neither changes the conclusion: from the
same state the sim drives off too (table above).

**What a learning cycle does now** (`nightlearn.py`, `sysid.py`,
`finetune_real.py`):

1. **sysid uses your laps too.** The last 40 of your laps of the combo (10 s
   or more of driving) are replayed from the database copy by shadow.py, as
   `run_sim2real.sh` does, beside the night's drive logs. The first cycle
   (gen 1, 10 episodes: 41 / 20 windows, "too little data") now always has
   enough. The night's drive windows are **weighted up** to at least 30 % of
   the fit (`sysid.NIGHT_SHARE`; they are the states the real car actually
   gets into), are never dropped when windows are sampled, and their
   held-out error is reported separately (`held_out_night`).
2. **Fine-tune from the real launch.** The night logs' hand-over states
   (station, offset, heading, speed, steer) become:
   - the **evaluation start** (their median): before / after, the A/B rule
     and the best update are judged from the hand-over the game gives, not
     from a flying start (that result is kept as `flying` in
     `finetune.json`);
   - **half of the training stints** (`LAUNCH_SHARE`): two thirds around the
     hand-overs (±8 m, ±0.25 m, ±0.02 rad) at 40-70 km/h, one third around
     the states the real car drifted into (every 3rd driven frame still on
     the road).
3. **The night's rule** for a candidate while neither policy laps the
   corrected car: it gets 50 m further **on average over the nominal and the
   20 randomised cars** (`rand_mean_m`), whatever their finishing count. Gen 2
   on 2026-12-06 went 534 m -> 2082 m in the corrected car and was rejected
   only because fewer randomised cars finished; the in-game A/B is the judge.
4. `cycle.json` records `player_laps` and `launch` (hand-overs, drift
   states). By hand: `--no-player-laps` for the night logs alone.

## Keeping the data, and milestones (2026-12-06)

Asked for: "keep the data for later analysis! and flag milestones".

**Nothing is deleted** (`crates/server/src/mlmiles.rs` keeps the full list):
episode rows (`mlnight_episodes`) and milestones (`mlnight_milestones`) are
never deleted; every driven episode's drive log is copied out of the runs
folder (which keeps 50) into `<models>/night/<combo>/logs/`, which nothing
prunes, and the episode row remembers that path (`log_path`); every
generation keeps its folder with `cycle.json` (sysid and fine-tune report)
and its A/B in the lineage. The RL driver's laps (`source = 'ghost'`) are
outside the laps clean-ups (those touch ai/remote or the player's). A screen
recording that covers a milestone episode is marked kept, so the video
storage limit leaves it.

Each episode row has: generation, model path, seed / × / hand-over speed,
distance, timed laps completed (`laps`), the best lap's time, validity and
row (`lap_id`), how it ended and the kept log.

**Download data** (Runs tab, above the episodes):
`GET /api/mlnight/export` is one JSON object per line, `?format=csv` the same
rows as one CSV (nested values as JSON text). Each row has a `type`:
`episode`, `generation` (with `base_model`, `combo`, `champion` and its A/B
results), `cycle` (a generation's `cycle.json` under `report`), `milestone`.

**Milestones**, stored once per combo (any model or generation), with the
episode, generation, time, the lap row (its recording in laptrace), the kept
drive log and the screen recording when OBS made one:

| milestone | reached when |
|---|---|
| first 500 m, first 1 km | an episode drove that far |
| first half lap | half the track's length (from the laps table; skipped when unknown) |
| first full lap | an episode completed a timed lap |
| 10 laps | 10 laps completed in total |
| 10 laps in a row | without an end in between, except "time is up: drive on" |
| within 5 % / 1 % of your PB | a valid lap that close to the player's PB |
| faster than your PB | a valid lap under it |

The PB is the player's own fastest valid timed lap for that
game/track/layout/car in the database (`source = 'player'`, excluded
sessions left out); with no PB, the PB milestones are skipped. Detection
(`mlmiles::detect`, a pure function over the combo's episode history and the
PB) runs after every driven episode over the whole history, so earlier
episodes get theirs too (stored without a push). A new one is logged, pushed
through ntfy as it is hit ("Night training milestone"), listed in *Last night*
(`… · new: first 500 m, first full lap`), shown in the Night training card's
milestone list, and marked ◆ on the Runs chart and in the episode table.

## The progress bar (2026-12-07)

The Setup card's night panel shows where the cycle is and how long until its next
result, from `night.progress` in `GET /api/mlnight` (`crates/server/src/mlprogress.rs`):

| phase | bar | time left |
|---|---|---|
| `collecting` | episode n of `learn_every` (the champion drives) | tonight's pace (start to start of its last 20 episodes) × episodes left |
| `learning` | nightlearn.py's own fraction of the whole cycle, its stage and PPO's `update k of N` | its estimate, moved on by the server between writes |
| `ab` | episode k of `ab_episodes`; the champion's paired average vs the candidate's so far | tonight's pace × episodes left |

Below it a thin bar for the night's hours (From → to) with now marked in the phase's
colour and a tick at each learning cycle started tonight.

**Learning numbers.** nightlearn.py writes `<gen dir>/progress.json`
(`ml/laptrace_ml/nightprogress.py`) at each stage and each logged PPO update, and
removes it when it is done. Stages: `wait` (a free GPU: no estimate, no fill),
`prepare` (DB copy, your laps replayed, sysid), `eval_before`, `train`, `eval_after`.
Training is real counts: the larger of update k / N and elapsed / `learn_minutes`
(rl.ppo stops at whichever comes first; its clock starts after its update-0
evaluation). The other stages are estimated from the newest trained sibling
generation: its `timing` in cycle.json (seconds per stage, written from now on), else
its `sysid_seconds` / `train_seconds` / `seconds`, else Lime Rock's 3070 times.
On Lime Rock (gen-007..027) a 15-minute cycle took 1250–1440 s: prepare 105–250 s,
training 915–960 s, the two evaluations ~100 s each.

Checked on the build PC on 2026-12-07 (5070 Ti, `--minutes 3`, gen-027 of Lime Rock as the parent,
506 drive logs, outside a live night): training started at +475 s, PPO's update 0 at
+507 s, its time limit at +697 s. From the first update line on, the predicted end of
training was within 10 s of the real one (`UPDATE0_S`, `TRAIN_OVER_S` in
nightprogress.py are from this run). `prepare` took 381 s against the 158 s estimated
from gen-027 (more logs, and another job on the other GPU): the stages without step
counts are only as good as the last generation's times. The run was stopped by its
watchdog when AC started about a minute into the last evaluation, so `eval_after` and the
written `timing` are covered by the unit tests only.
