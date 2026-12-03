# ML driver, phase 1 — imitation from the driver's laps

Generated 2026-12-01 21:11 on the training PC. Part of #98. Reproduce with `ml/run.sh` (see `ml/README.md`).

**What was tested.** For each of the track/car combos with the most player laps, two small networks learn to predict steering, throttle and brake from the car's speed, its offset and heading against the track's reference line, and the line's curvature over the next 200 m. They are checked **open loop** on laps they never saw: fed the driver's real state at each moment, how close are their inputs to his? The baseline, *lookup*, is no model at all: the average input of the training laps at the same metre of track. Beating it means the network reacts to where the car actually is, not just to where it is on the lap.

Errors: steering as % of the held-out lap's steering range (1st–99th percentile); throttle and brake in % pedal. Braking points: the driver's brake applications (brake above 15% after half a second off it) matched to the model's within 80 m; + means the model brakes later.

## Summary

Each network was trained 3 times (seeds 0..2); errors are the mean over seeds, ± half the spread. Lookup has no randomness. Plots and per-corner tables are from seed 0.

| Combo | laps (train/val/test) | model | steer err | throttle err | brake err | braking point mean abs | missed / extra |
|---|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 8/1/2 | lookup | 7.3% | 15.1% | 2.4% | 21.1 m (bias -21.1 m) | 2.0/2.0 of 4 |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 8/1/2 | mlp | 6.7% ±0.2 | 10.7% ±0.6 | 1.8% ±0.2 | 8.2 m ±1.8 (bias -4.2 m ±2.6) | 2.0/0.3 of 4 |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 8/1/2 | gru | 6.4% ±0.6 | 10.8% ±0.8 | 1.5% ±0.1 | 7.9 m ±2.2 (bias -6.8 m ±2.2) | 2.0/0.0 of 4 |
| Kyalami GP · Ferrari 296 GT3 | 8/1/2 | lookup | 3.6% | 13.2% | 4.6% | 10.0 m (bias -7.0 m) | 1.0/1.0 of 18 |
| Kyalami GP · Ferrari 296 GT3 | 8/1/2 | mlp | 3.3% ±0.0 | 11.6% ±0.1 | 4.4% ±0.1 | 13.7 m ±2.0 (bias -7.2 m ±2.1) | 0.7/1.3 of 18 |
| Kyalami GP · Ferrari 296 GT3 | 8/1/2 | gru | 3.3% ±0.1 | 11.1% ±0.4 | 3.7% ±0.1 | 10.8 m ±1.2 (bias -7.1 m ±2.2) | 1.0/1.0 of 18 |
| lilski_road_america · ks_mazda_mx5_cup | 7/1/2 | lookup | 5.2% | 9.9% | 4.0% | 7.1 m (bias -2.6 m) | 3.0/2.0 of 17 |
| lilski_road_america · ks_mazda_mx5_cup | 7/1/2 | mlp | 5.7% ±0.1 | 9.1% ±0.1 | 2.9% ±0.0 | 8.5 m ±0.7 (bias -2.0 m ±0.7) | 1.7/0.0 of 17 |
| lilski_road_america · ks_mazda_mx5_cup | 7/1/2 | gru | 4.8% ±0.1 | 7.8% ±0.2 | 2.5% ±0.1 | 5.1 m ±1.6 (bias -0.4 m ±0.7) | 0.0/0.0 of 17 |

## Findings

- **rt_lime_rock_park no_chicane · ks_mazda_mx5_cup**: GRU is the better network — steering 6.4% vs lookup 7.3% (13% lower), throttle 10.8% vs 15.1%, brake 1.5% vs 2.4%. Braking points within 7.9 m on average (lookup 21.1 m), 2.0 of 4 missed (mean over seeds). Hardest corner: C1 (radius 69 m).
- **Kyalami GP · Ferrari 296 GT3**: GRU is the better network — steering 3.3% vs lookup 3.6% (7% lower), throttle 11.1% vs 13.2%, brake 3.7% vs 4.6%. Braking points within 10.8 m on average (lookup 10.0 m), 1.0 of 18 missed (mean over seeds). Hardest corner: C15 (radius 29 m).
- **lilski_road_america · ks_mazda_mx5_cup**: GRU is the better network — steering 4.8% vs lookup 5.2% (8% lower), throttle 7.8% vs 9.9%, brake 2.5% vs 4.0%. Braking points within 5.1 m on average (lookup 7.1 m), 0.0 of 17 missed (mean over seeds). Hardest corner: C3 (radius 41 m).
- Read across combos: the gain over the lookup is largest on throttle and brake, where the networks react to the car's actual speed rather than the lap's average, and small on steering, where a same-driver average is already close. That is the expected shape for imitation of one driver; it is a starting policy for phase 2, not a faster one.
- Corners on the EVO line (built from driven laps, not an AI file) include a few artefacts near the start line, where that line's seam bends it; their near-zero errors are those.

## rt_lime_rock_park no_chicane · ks_mazda_mx5_cup

Game `ac`. Reference line: ai line, 2360 m. Test laps: #6 (1:00.571), #15 (0:59.354). Validation (early stopping): #9 (0:59.480). Trained on NVIDIA GeForce RTX 3070 Ti.

| model | parameters | epochs | train time | inference (1 step) |
|---|---|---|---|---|
| mlp | 19,971 | 95 | 4.1 s | 0.1 ms |
| gru | 42,723 | 74 | 4.4 s | 0.195 ms |

![trace](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-trace.png)

![map](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-map.png)

Per corner (corners found from the line's curvature, radius under 200 m; numbered from the start line, not the track's own turn numbers):

| corner | radius | lookup steer / brake | MLP steer / brake | GRU steer / brake |
|---|---|---|---|---|
| C1 (R) | 69 m | 11.8% / 8.4% | 12.0% / 6.4% | 11.5% / 5.2% |
| C2 (L) | 64 m | 10.8% / 2.0% | 9.3% / 1.5% | 8.1% / 1.8% |
| C3 (R) | 73 m | 14.9% / 0.0% | 11.9% / 0.8% | 11.9% / 0.1% |
| C4 (R) | 96 m | 10.7% / 1.7% | 9.3% / 0.6% | 8.4% / 0.4% |
| C5 (R) | 107 m | 6.6% / 2.5% | 7.1% / 2.1% | 6.3% / 1.5% |
| C6 (R) | 127 m | 4.4% / 0.0% | 4.8% / 0.1% | 4.4% / 0.0% |

![corners](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-corners.png)

![braking](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-braking.png)

![training](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-training.png)

## Kyalami GP · Ferrari 296 GT3

Game `evo`. Reference line: driven laps (server), 4489 m. Test laps: #43 (1:53.742), #54 (1:54.279). Validation (early stopping): #45 (1:53.007). Trained on NVIDIA GeForce RTX 3070 Ti.

| model | parameters | epochs | train time | inference (1 step) |
|---|---|---|---|---|
| mlp | 19,971 | 60 | 3.3 s | 0.101 ms |
| gru | 42,723 | 60 | 6.3 s | 0.192 ms |

![trace](evo-kyalami-gp-ferrari_296_gt3-trace.png)

![map](evo-kyalami-gp-ferrari_296_gt3-map.png)

Per corner (corners found from the line's curvature, radius under 200 m; numbered from the start line, not the track's own turn numbers):

| corner | radius | lookup steer / brake | MLP steer / brake | GRU steer / brake |
|---|---|---|---|---|
| C1 (L) | 38 m | 0.6% / 0.1% | 2.1% / 0.0% | 1.0% / 0.0% |
| C2 (L) | 30 m | 4.3% / 8.7% | 5.4% / 7.9% | 5.9% / 7.0% |
| C3 (R) | 71 m | 5.4% / 0.0% | 4.6% / 0.4% | 5.6% / 0.3% |
| C4 (L) | 136 m | 4.6% / 1.1% | 2.6% / 2.9% | 4.1% / 2.8% |
| C5 (L) | 50 m | 3.7% / 6.7% | 3.1% / 6.2% | 4.0% / 6.1% |
| C6 (R) | 28 m | 3.1% / 1.6% | 3.0% / 1.4% | 3.9% / 1.4% |
| C7 (L) | 31 m | 3.0% / 0.3% | 2.7% / 0.0% | 3.2% / 0.1% |
| C8 (R) | 72 m | 5.3% / 6.8% | 5.6% / 8.1% | 4.9% / 3.5% |
| C9 (L) | 54 m | 3.6% / 5.8% | 2.6% / 4.7% | 2.7% / 5.3% |
| C10 (L) | 87 m | 4.2% / 5.8% | 4.7% / 4.5% | 4.3% / 5.5% |
| C11 (R) | 82 m | 4.2% / 0.8% | 4.7% / 3.5% | 4.0% / 1.0% |
| C12 (L) | 31 m | 3.2% / 7.6% | 3.4% / 5.8% | 3.4% / 5.5% |
| C13 (L) | 168 m | 3.7% / 2.6% | 2.7% / 0.0% | 2.6% / 4.7% |
| C14 (L) | 183 m | 6.7% / 2.4% | 3.3% / 0.0% | 4.2% / 6.1% |
| C15 (R) | 29 m | 5.8% / 12.6% | 3.9% / 13.4% | 4.8% / 10.7% |
| C16 (L) | 154 m | 7.7% / 0.0% | 3.9% / 1.0% | 4.6% / 0.3% |
| C17 (R) | 75 m | 3.7% / 9.8% | 3.3% / 8.9% | 3.2% / 1.8% |
| C18 (L) | 33 m | 5.6% / 6.9% | 4.5% / 7.1% | 5.3% / 6.4% |
| C19 (L) | 30 m | 0.5% / 0.0% | 1.6% / 0.1% | 0.6% / 0.0% |
| C20 (R) | 29 m | 0.5% / 0.1% | 1.7% / 0.0% | 0.7% / 0.0% |

![corners](evo-kyalami-gp-ferrari_296_gt3-corners.png)

![braking](evo-kyalami-gp-ferrari_296_gt3-braking.png)

![training](evo-kyalami-gp-ferrari_296_gt3-training.png)

## lilski_road_america · ks_mazda_mx5_cup

Game `ac`. Reference line: ai line, 6420 m. Test laps: #21 (2:57.630), #31 (3:00.329). Validation (early stopping): #23 (2:39.589). Trained on NVIDIA GeForce RTX 3070 Ti.

| model | parameters | epochs | train time | inference (1 step) |
|---|---|---|---|---|
| mlp | 19,971 | 55 | 4.1 s | 0.112 ms |
| gru | 42,723 | 66 | 10.0 s | 0.201 ms |

![trace](ac-lilski_road_america-default-ks_mazda_mx5_cup-trace.png)

![map](ac-lilski_road_america-default-ks_mazda_mx5_cup-map.png)

Per corner (corners found from the line's curvature, radius under 200 m; numbered from the start line, not the track's own turn numbers):

| corner | radius | lookup steer / brake | MLP steer / brake | GRU steer / brake |
|---|---|---|---|---|
| C1 (R) | 88 m | 5.0% / 13.4% | 1.8% / 8.3% | 2.3% / 9.5% |
| C2 (R) | 56 m | 6.0% / 7.7% | 2.9% / 3.5% | 3.6% / 5.4% |
| C3 (L) | 41 m | 2.3% / 22.8% | 2.1% / 10.8% | 2.4% / 9.8% |
| C4 (L) | 53 m | 3.5% / 6.7% | 3.4% / 6.0% | 3.4% / 4.7% |
| C5 (R) | 114 m | 2.5% / 0.0% | 1.8% / 0.9% | 1.8% / 0.0% |
| C6 (L) | 42 m | 3.1% / 13.7% | 2.7% / 9.5% | 2.5% / 7.8% |
| C7 (R) | 117 m | 1.8% / 0.0% | 1.9% / 0.9% | 1.9% / 0.0% |
| C8 (R) | 182 m | 3.1% / 0.0% | 2.4% / 2.5% | 2.6% / 0.0% |
| C9 (R) | 47 m | 3.3% / 17.0% | 2.0% / 11.3% | 3.5% / 8.5% |
| C10 (L) | 121 m | 2.4% / 0.0% | 2.2% / 0.0% | 1.8% / 0.0% |
| C11 (R) | 62 m | 3.0% / 7.9% | 2.8% / 6.4% | 3.0% / 5.7% |

![corners](ac-lilski_road_america-default-ks_mazda_mx5_cup-corners.png)

![braking](ac-lilski_road_america-default-ks_mazda_mx5_cup-braking.png)

![training](ac-lilski_road_america-default-ks_mazda_mx5_cup-training.png)

## Limits

- About ten laps per combo, all the driver's. The networks see a few thousand samples of one driver's style, so they imitate it; they cannot beat it yet.
- Open loop only: errors do not compound here. A model that drives (phase 2, uinput) feeds on its own mistakes, and a 5% steering error held for a second puts the car off the line. Expect closed loop to be harder than these numbers.
- No grip or yaw-rate input: the stored samples carry speed, inputs and position, not the car's slip, so the model cannot see a slide coming. Heading is taken from the path.
- The EVO reference line is the server's line built from driven laps, not a game AI line.
