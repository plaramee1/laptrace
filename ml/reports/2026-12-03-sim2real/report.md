# RL driver sim-to-real: the sim3 car corrected by real laps (#249)

Generated 2026-12-03 10:57. Run directory `2026-12-03-sim2real` (under the models dir). Reproduce with `ml/run_sim2real.sh`.

## Sim vs real on held-out real laps

Each 1.5 s window of a held-out real lap is replayed from the real state with the real inputs. *Offset* = how far from where the real car ended up (m), *yaw* = RMS yaw-rate error on the way (deg/s, path heading rate; the telemetry has no yaw angle, so body slip is not observed), *speed* = mean speed error over the window (km/h). *Before* = the sim3 car the policy was trained in; *after* = corrected.

| Combo | held-out laps (rule) | windows train / held out | offset before → after | yaw before → after | speed before → after |
|---|---|---|---|---|---|
| ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup | 4 (laps not in the policy's dataset) | 1932 / 613 | 1.49 → **1.07** m | 4.81 → **4.43** | 1.71 → **1.15** |
| evo-kyalami-gp-ferrari_296_gt3 | 3 (laps not in the policy's dataset) | 3000 / 794 | 0.99 → **0.95** m | 5.71 → **6.00** | 2.54 → **2.03** |

## What the fit changed

| Combo | G | bias | cf / cr | delay (steps) | column lag s | relaxation m | accel × | brake × | coast × | grip × | kept |
|---|---|---|---|---|---|---|---|---|---|---|---|
| ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup | -0.6022 → -0.5921 | 0.0000 | 28.0 → 37.3 / 38.1 | 2 → 0 | 0.10 | 0.0 | 0.901 | 0.810 | 0.508 | 0.941 | fit |
| evo-kyalami-gp-ferrari_296_gt3 | -0.2623 → -0.2886 | 0.0000 | 37.0 / 68.1 | 2 → 1 | 0.00 → 0.03 | 0.0 | 0.951 | 1.153 | 0.505 | 1.000 | fit |

## Policies

Laps from the evaluation start; randomised = 20 held-out randomised cars (seed 4242) in the corrected car.

| Combo | sim3 policy, corrected car | fine-tuned, corrected car | randomised finished | sim3 car: before → after | verdict |
|---|---|---|---|---|---|
| ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup | 1:01.628 | 1:01.132 | 2 → 13/20 | 1:02.133 → DNF | **accepted**: corrected-car lap 1:01.628 -> 1:01.132, randomised cars finished 2 -> 13/20 |
| evo-kyalami-gp-ferrari_296_gt3 | DNF | 1:58.548 | 5 → 7/20 | 2:00.057 → 1:59.389 | **accepted**: corrected-car lap DNF -> 1:58.548, randomised cars finished 5 -> 7/20 |

### Policy vs your inputs on the held-out laps (shadow replay)

Mean |policy − you|, steer (game units) / gas / brake.

| Combo | sim3 policy | fine-tuned |
|---|---|---|
| ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup | 0.034 / 0.353 / 0.038 | 0.035 / 0.329 / 0.034 |
| evo-kyalami-gp-ferrari_296_gt3 | 0.117 / 0.284 / 0.088 | 0.116 / 0.280 / 0.088 |

## Using the models

Accepted: ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup, evo-kyalami-gp-ferrari_296_gt3 (`work/rl/<combo>.rl.pt`). Rejected policies are kept as `<combo>.rejected.pt`, which nothing loads.

drive.py's automatic choice (models.py, #234) uses this run only once it is marked finished: `cp report/report.md README.md` in the run directory (or run `run_sim2real.sh` with FINISH=1). Until then choose a model by path on the RL driver page.
