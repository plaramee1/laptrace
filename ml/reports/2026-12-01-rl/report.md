# ML driver, phase 3 — reinforcement learning in the lap simulator

Generated 2026-12-02 02:18 on the training PC. Part of #98. Reproduce with `ml/run_rl.sh` (see `ml/README.md`).

**What was tested.** simlap.rs (#97) computes the fastest lap the car's own learnt limits allow on a fixed line; it takes no inputs. Here the same limits drive a car that *takes* inputs (`laptrace_ml/env.py`): a point mass on the track's reference line, steering through a steering-to-curvature map identified from the driver's laps, pedals through the envelope's forward and braking acceleration, and the envelope's friction ellipse as a hard cap — a demand past it is scaled back, so the car runs wide or brakes less, never more grip. The phase-1 GRU (imitation of the driver) starts the policy; PPO on the 3070 Ti improves it, rewarded for metres gained per step and penalised for leaving the track (centre more than 0.75 m past an edge) or spinning. All laps below are driven in that environment except the driver's best (the real lap) and the simlap ideal (simlap's own answer).

## Summary

| Combo | Driver's best | simlap ideal | imitation | RL | RL vs driver | RL vs ideal |
|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 0:58.297 | 0:56.890 (lap line) | off at 163 m | 0:58.978 | +0.681 s | +2.088 s |
| Kyalami GP · Ferrari 296 GT3 | 1:51.261 | 1:46.976 (lap line) | off at 191 m | 1:48.058 | -3.203 s | +1.082 s |
| lilski_road_america · ks_mazda_mx5_cup | 2:38.266 | 2:32.014 (ai line) | off at 156 m | DNF |  |  |

## Findings

- **The imitation cannot drive a lap on its own.** Closed loop, the phase-1 GRU leaves the track within 200 m on all three combos: its small open-loop errors (phase 1) add up once it drives on its own outputs. So "beat the imitation" is met trivially. The useful comparisons are against the driver's best and against simlap's ideal.
- **RL fixes that in minutes.** Started from those same weights, PPO completes Lime Rock laps after ~140 updates and Kyalami laps after ~100: 33 M steps (about 300 h of driving) in 15–25 min per combo on the 3070 Ti.
- **Kyalami (GT3, EVO): RL 1:48.06, 3.2 s under the driver's 1:51.26 and 1.1 s off simlap's 1:46.98.** Most of the gain is on the throttle: on the exits of C1, C7, C10/C11 and C17 it accelerates as hard as the envelope allows, where the driver's best runs below it (bottom plot of the speed figure: the gap grows on the straights after those corners). In C10 (+20 km/h) and C17 (+27 km/h at the slowest point) it carries much more speed on a tighter apex. It gives time back in C13/C14 (lifts where the driver stays flat) and C8 (−13 km/h on a wider line). Braking points are mostly the same or 10–15 m later. The "brakes 35–120 m earlier" rows are light early brake dabs, not its main braking point.
- **Lime Rock (MX5, AC): RL 58.98 s, 0.68 s slower than the driver's 58.30 s.** It gains in C2 and C5 (+5 km/h at the slowest point, tighter apex) and loses in C6 (it brakes where the driver is flat, −21 km/h) and C1. Note that the line-following check driver itself is 3.7 % slower than simlap here: the MX5's steering map is weak (replaying the driver's steering explains his path barely better than ignoring it: 1.98 m vs 2.33 m), so the car in this environment is harder to place than the real one.
- **Road America (MX5, AC): no full RL lap.** It always goes off at the Kink (≈ 4270 m), and in other runs at the Carousel (≈ 3850 m), both long flat-out right-handers. The driver takes the Kink at 178 km/h holding 13.9 m/s². The envelope gives 9.3–10.4 m/s² at that speed: above 160 km/h it is learnt from few cornering samples and falls off. Even with the driver's own grip allowed there (the floor below), the car has to lift slightly, a move the driver never makes and PPO did not learn in 1000 updates. Driven stretch by stretch from the driver's own state, RL is faster than him on 8 of 11 stretches (e.g. C3 17.93 vs 18.49 s, C11 20.38 vs 21.24 s), slower in C1 (by 0.02 s) and C7, and off in C8 (the Kink).
- **No exploit found.** The environment caps every step at the envelope (max grip use 1.000, lateral at most 1.000× the limit). A demand past it gives *less* grip than the limit, as a tyre past its peak does, so asking for too much costs time. The 40–46 % "asking for more" is mostly small steering overshoot that the cap trims. Like simlap, the driver's own grip is allowed where his best lap beat the envelope: RL uses that on 1–4 % of the lap, at most 1.06–1.08× the envelope. Where RL is faster than simlap's ideal at the same metre, it is on a wider line (median radius 114 m vs 95 m at Kyalami, 83 vs 77 m at Lime Rock) and on exits where simlap's ideal follows the driver's own path. **Caveat for Kyalami:** EVO has no AI-line file, so its track edges are the server's approximation (a fixed ±5 m around the driven line). RL's line choices there are only as good as those edges; check C10, C11 and C17 against the real track width before trusting their gains.
- **What the environment does not have** (beyond simlap's own list): yaw dynamics beyond a steering lag, weight transfer, gears, kerbs. It is a point mass with the car's learnt grip, steered through a fitted map.
- **Next:** at Road America, more training aimed at the Kink (or a speed-aware lift prior). For Kyalami, real edges from the EVO track files before reading its line gains literally. Phase 2 (uinput) is where these policies meet the real car.

## Checks

**Python port vs simlap.rs**, same database, same laps (`check_simlap.py`; Rust from `GET /api/laps/{id}/sim` and `/sim/samples`):

| Combo | laps | line | lap Rust / Python | envelope max diff | speed max diff |
|---|---|---|---|---|---|
| ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup | 9 / 9 | lap / lap | 56890 / 56890 ms | 4.7e-07 m/s² | 1.2e-05 km/h |
| evo-kyalami-gp-ferrari_296_gt3 | 8 / 8 | lap / lap | 106976 / 106976 ms | 4.7e-07 m/s² | 1.2e-05 km/h |
| ac-lilski_road_america-default-ks_mazda_mx5_cup | 6 / 6 | ai / ai | 152014 / 152014 ms | 4.7e-07 m/s² | 1.2e-05 km/h |

**Environment vs simlap on the same line.** A hand-written driver (no learning) follows the reference line and chases 98 % of simlap's speed profile on that same line, with the same envelope (at 100 % it has no margin left for its own tracking error and goes off: the environment, like a real car, punishes asking for more than the grip). It should lap a little slower than simlap, never faster; the gap is the 2 % margin, its tracking error and coasting, which simlap does not model.

| Combo | simlap on the reference line | line-following driver in the environment | difference |
|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 0:57.331 | 0:59.465 | +3.7 % |
| Kyalami GP · Ferrari 296 GT3 | 1:57.421 | 2:00.077 | +2.3 % |
| lilski_road_america · ks_mazda_mx5_cup | 2:31.963 | 2:37.919 | +3.9 % |

**Steering map** (`fit_car`): replaying the driver's own steering from his own state for 1.5 s, how far the car ends from where his did — against ignoring the steering altogether.

| Combo | gain | understeer u | lag | replay error | steering ignored | plain regression gain |
|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | -0.4462 | 0.0020 | 0.30 s | 1.98 m | 2.33 m | -0.1635 |
| Kyalami GP · Ferrari 296 GT3 | -0.0944 | 0.0006 | 0.15 s | 1.53 m | 3.34 m | -0.0787 |
| lilski_road_america · ks_mazda_mx5_cup | -0.2559 | 0.0006 | 0.30 s | 1.33 m | 1.61 m | -0.1828 |

**Limits (no exploit).** The environment cannot give more than the envelope; these numbers check it on each RL lap, and look at the places RL is faster than simlap's ideal at the same metre.

| Combo | max grip use | max lateral / limit | on the driver's own grip (floor) | time asking for more than the grip | top speed / fastest seen | past an edge (allowed) | faster than ideal | there: RL radius vs ideal's |
|---|---|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 1.000 | 0.999 | 4.0 % of the lap, up to 1.06× the envelope | 46.4 % | 189 / 191 km/h | 0.00 m (0.75 m) | 8 % of the lap, up to 6 km/h | 83 m vs 77 m |
| Kyalami GP · Ferrari 296 GT3 | 1.000 | 1.000 | 1.0 % of the lap, up to 1.08× the envelope | 39.9 % | 236 / 236 km/h | 0.35 m (0.75 m) | 24 % of the lap, up to 33 km/h | 114 m vs 95 m |

## rt_lime_rock_park no_chicane · ks_mazda_mx5_cup

Game `ac`. simlap: 9 valid laps, lap line. RL: 51 evaluations, best at update 960, 32.8 M steps (303 h of driving) in 15 min on NVIDIA GeForce RTX 3070 Ti. Laps start at 1117 m along the line (a straight where the driver's best was on the line). Track edges: the game AI file; the driver's own valid laps are past them by more than 0.75 m for 0.7 % of samples.

![speed](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-speed.png)

Per corner. *Lap* columns: time over the corner's stretch (halfway from the previous apex to halfway to the next) within each full lap. *From the driver's state*: imitation and RL each driven over just that stretch, starting from the driver's best lap's state at its start, against his time over the same stretch. *What RL does*: against the driver's best lap — braking point, slowest speed, how far inside at the apex, speed 60 m after the corner.

| corner | radius | Driver | ideal | RL | RL gain | from the driver's state: driver / imitation / RL | what RL does differently |
|---|---|---|---|---|---|---|---|
| C1 (R) | 69 m | 14.04 | 13.76 | 14.24 | -0.20 | 14.04 / off / 14.20 | brakes 10 m later, +5.4 km/h at the slowest point |
| C2 (L) | 64 m | 5.96 | 5.89 | 5.86 | +0.10 | 5.97 / off / 5.95 | +4.9 km/h at the slowest point, exit -11.9 km/h |
| C3 (R) | 73 m | 8.27 | 7.96 | 8.28 | -0.02 | 8.27 / off / 8.27 | exit +5.0 km/h |
| C4 (R) | 96 m | 9.39 | 9.03 | 9.53 | -0.14 | 9.39 / off / 9.58 | brakes (the driver does not), -12.1 km/h at the slowest point, exit +2.2 km/h |
| C5 (R) | 107 m | 8.09 | 7.87 | 7.93 | +0.16 | 8.08 / off / 7.95 | brakes 12 m earlier, apex 2.2 m tighter, exit +3.2 km/h |
| C6 (R) | 127 m | 12.56 | 12.38 | 13.14 | -0.58 | 12.57 / off / 13.20 | brakes (the driver does not), -21.5 km/h at the slowest point, apex 3.0 m wider, exit -9.2 km/h |

![corners](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-corners.png)

![map](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-map.png)

![grip](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-grip.png)

![training](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-training.png)

## Kyalami GP · Ferrari 296 GT3

Game `evo`. simlap: 8 valid laps, lap line. RL: 51 evaluations, best at update 960, 32.8 M steps (303 h of driving) in 19 min on NVIDIA GeForce RTX 3070 Ti. Laps start at 2058 m along the line (a straight where the driver's best was on the line). Track edges: approximate (built from driven laps); the driver's own valid laps are past them by more than 0.75 m for 0.0 % of samples.

![speed](evo-kyalami-gp-ferrari_296_gt3-speed.png)

Per corner. *Lap* columns: time over the corner's stretch (halfway from the previous apex to halfway to the next) within each full lap. *From the driver's state*: imitation and RL each driven over just that stretch, starting from the driver's best lap's state at its start, against his time over the same stretch. *What RL does*: against the driver's best lap — braking point, slowest speed, how far inside at the apex, speed 60 m after the corner.

| corner | radius | Driver | ideal | RL | RL gain | from the driver's state: driver / imitation / RL | what RL does differently |
|---|---|---|---|---|---|---|---|
| C1 (L) | 38 m | 6.11 | 5.85 | 5.92 | +0.19 | 6.11 / off / off | +4.7 km/h at the slowest point, exit +8.8 km/h |
| C2 (L) | 30 m | 10.20 | 9.74 | 9.98 | +0.23 | 10.22 / off / 10.04 | brakes 122 m earlier, +3.3 km/h at the slowest point, apex 3.1 m wider, exit +3.9 km/h |
| C3 (R) | 71 m | 3.32 | 3.25 | 3.04 | +0.28 | 3.31 / 3.99 / 3.46 | brakes 44 m earlier, +7.3 km/h at the slowest point, apex 1.8 m tighter, exit -8.1 km/h |
| C4 (L) | 136 m | 2.90 | 2.76 | 2.87 | +0.03 | 2.91 / 2.85 / 2.97 | -8.7 km/h at the slowest point, exit +5.0 km/h |
| C5 (L) | 50 m | 3.29 | 3.24 | 3.14 | +0.15 | 3.30 / off / 3.45 | brakes 35 m earlier, +4.4 km/h at the slowest point, apex 1.7 m tighter, exit +3.6 km/h |
| C6 (R) | 28 m | 1.02 | 1.00 | 1.07 | -0.04 | 1.03 / 1.06 / 1.06 | brakes 36 m earlier, +1.8 km/h at the slowest point, apex 3.5 m wider, exit +4.1 km/h |
| C7 (L) | 31 m | 6.44 | 6.15 | 6.16 | +0.27 | 6.43 / 6.27 / 6.27 | brakes 36 m earlier, apex 2.7 m tighter, exit +4.7 km/h |
| C8 (R) | 72 m | 8.96 | 8.68 | 8.97 | -0.01 | 8.96 / off / 9.60 | brakes 10 m later, -12.8 km/h at the slowest point, apex 5.6 m wider, exit -6.3 km/h |
| C9 (L) | 54 m | 8.12 | 8.01 | 8.12 | -0.01 | 8.11 / off / 8.16 | brakes 11 m later |
| C10 (L) | 87 m | 5.29 | 4.77 | 4.79 | +0.50 | 5.30 / off / 4.93 | brakes 10 m later, +20.3 km/h at the slowest point, exit +5.6 km/h |
| C11 (R) | 82 m | 6.75 | 6.52 | 6.40 | +0.35 | 6.75 / off / 6.65 | brakes 11 m later, +6.9 km/h at the slowest point, apex 3.3 m tighter, exit +9.2 km/h |
| C12 (L) | 31 m | 13.59 | 12.79 | 13.28 | +0.31 | 13.58 / off / 13.39 | brakes 16 m earlier, exit -2.5 km/h |
| C13 (L) | 168 m | 4.94 | 4.93 | 4.98 | -0.05 | 4.95 / off / 4.95 | -8.9 km/h at the slowest point, apex 1.4 m tighter, exit -17.8 km/h |
| C14 (L) | 183 m | 2.94 | 2.94 | 3.16 | -0.21 | 2.96 / off / 3.14 | brakes (the driver does not), -16.0 km/h at the slowest point, exit -12.2 km/h |
| C15 (R) | 29 m | 7.25 | 7.06 | 7.20 | +0.05 | 7.25 / off / 7.46 | +4.1 km/h at the slowest point, apex 1.2 m wider |
| C16 (L) | 154 m | 3.49 | 3.39 | 3.44 | +0.05 | 3.50 / 3.50 / 3.47 | apex 1.9 m tighter, exit +23.7 km/h |
| C17 (R) | 75 m | 4.41 | 4.22 | 3.74 | +0.67 | 4.42 / 4.16 / 3.96 | brakes 14 m later, +26.5 km/h at the slowest point, apex 3.1 m tighter, exit +17.4 km/h |
| C18 (L) | 33 m | 8.42 | 7.97 | 8.01 | +0.41 | 8.43 / off / 8.19 | +7.4 km/h at the slowest point, apex 1.7 m wider |
| C19 (L) | 30 m | 3.33 | 3.23 | 3.22 | +0.11 | 3.33 / 3.29 / 3.25 | +3.3 km/h at the slowest point, apex 4.1 m tighter, exit +8.5 km/h |
| C20 (R) | 29 m | 0.47 | 0.46 | 0.56 | -0.08 | 0.47 / off / off | +3.5 km/h at the slowest point, apex 4.2 m wider, exit +8.7 km/h |

![corners](evo-kyalami-gp-ferrari_296_gt3-corners.png)

![map](evo-kyalami-gp-ferrari_296_gt3-map.png)

![grip](evo-kyalami-gp-ferrari_296_gt3-grip.png)

![training](evo-kyalami-gp-ferrari_296_gt3-training.png)

## lilski_road_america · ks_mazda_mx5_cup

Game `ac`. simlap: 6 valid laps, ai line. RL: 51 evaluations, best at update 920, 32.8 M steps (303 h of driving) in 19 min on NVIDIA GeForce RTX 3070 Ti. Laps start at 4514 m along the line (a straight where the driver's best was on the line). Track edges: the game AI file; the driver's own valid laps are past them by more than 0.75 m for 0.0 % of samples.

![speed](ac-lilski_road_america-default-ks_mazda_mx5_cup-speed.png)

Per corner. *Lap* columns: time over the corner's stretch (halfway from the previous apex to halfway to the next) within each full lap. *From the driver's state*: imitation and RL each driven over just that stretch, starting from the driver's best lap's state at its start, against his time over the same stretch. *What RL does*: against the driver's best lap — braking point, slowest speed, how far inside at the apex, speed 60 m after the corner.

| corner | radius | Driver | ideal | RL | RL gain | from the driver's state: driver / imitation / RL | what RL does differently |
|---|---|---|---|---|---|---|---|
| C1 (R) | 88 m | 19.95 | 19.09 |  |  | 19.96 / off / 19.98 |  |
| C2 (R) | 56 m | 20.37 | 19.87 |  |  | 20.36 / off / 20.30 |  |
| C3 (L) | 41 m | 18.50 | 17.36 |  |  | 18.49 / off / 17.93 |  |
| C4 (L) | 53 m | 8.73 | 8.04 |  |  | 8.72 / off / 8.31 |  |
| C5 (R) | 114 m | 8.33 | 8.00 |  |  | 8.32 / off / 8.22 |  |
| C6 (L) | 42 m | 11.15 | 11.04 |  |  | 11.14 / off / 11.06 |  |
| C7 (R) | 117 m | 12.30 | 12.28 |  |  | 12.31 / off / 13.17 |  |
| C8 (R) | 182 m | 15.03 | 15.23 |  |  | 15.04 / off / off |  |
| C9 (R) | 47 m | 14.18 | 13.59 |  |  | 14.19 / off / 13.93 |  |
| C10 (L) | 121 m | 8.47 | 7.62 |  |  | 8.46 / off / 8.01 |  |
| C11 (R) | 62 m | 21.24 | 19.90 |  |  | 21.24 / off / 20.38 |  |

![map](ac-lilski_road_america-default-ks_mazda_mx5_cup-map.png)

![training](ac-lilski_road_america-default-ks_mazda_mx5_cup-training.png)

