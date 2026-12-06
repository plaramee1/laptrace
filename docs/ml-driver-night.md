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
