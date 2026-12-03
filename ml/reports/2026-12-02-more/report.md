# ML driver, phase 3 — reinforcement learning in the lap simulator

Generated 2026-12-02 19:32 on the training PC. Part of #98. Reproduce with `ml/run_rl.sh` (see `ml/README.md`).

**What was tested.** simlap.rs (#97) computes the fastest lap the car's own learnt limits allow on a fixed line; it takes no inputs. Here the same limits drive a car that *takes* inputs (`laptrace_ml/env.py`): a point mass on the track's reference line, steering through a steering-to-curvature map identified from the driver's laps, pedals through the envelope's forward and braking acceleration, and the envelope's friction ellipse as a hard cap — a demand past it is scaled back, so the car runs wide or brakes less, never more grip. The phase-1 GRU (imitation of the driver) starts the policy; PPO on the 3070 Ti improves it, rewarded for metres gained per step and penalised for leaving the track (centre more than 0.75 m past an edge) or spinning. All laps below are driven in that environment except the driver's best (the real lap) and the simlap ideal (simlap's own answer).

## Summary

| Combo | Driver's best | simlap ideal | imitation | RL | RL vs driver | RL vs ideal |
|---|---|---|---|---|---|---|
| Laguna Seca GP · Mazda MX-5 ND Cup | 1:44.721 | 1:40.217 (lap line) | off at 53 m | 1:37.952 | -6.769 s | -2.265 s |

**Run.** `GPU=5070 EXTRA=evo-laguna_seca-gp-mazda_mx_5_nd_cup ml/run_more.sh 2026-12-02-more` on the game PC, on a DB copy taken 2026-12-02 18:02. Models, ghosts and pit-exit paths are in `~/laptrace-ml/models/2026-12-02-more/` (drive.py layout); nothing was imported into the live server. It trained on the 5070 Ti because another job held the 3070 Ti all evening (the driver's call).

**Which combos.** Only three combos have 6 or more valid player laps, and all three already had phase-3 models (`~/laptrace-ml/models/2026-12-02`). So no combo met the bar. Laguna Seca MX-5 was the next best, with 5 valid laps, so it was trained anyway (`EXTRA`). Treat it as below the bar: it had 3 training laps, 1 validation lap and 1 test lap.

| Combo | valid / timed laps | RL model | lap (RL vs driver) |
|---|---|---|---|
| AC Lime Rock (no chicane) · MX-5 Cup | 9 / 11 | 2026-12-02 (already had one) | 58.554 vs 58.297 (+0.26 s) |
| EVO Kyalami GP · Ferrari 296 GT3 | 8 / 14 | 2026-12-02 (already had one) | 1:48.058 vs 1:51.261 (-3.20 s) |
| AC Road America · MX-5 Cup | 6 / 10 | 2026-12-02 (already had one) | DNF: off at the Kink (4279 m) |
| EVO Laguna Seca GP · MX-5 ND Cup | 5 / 5 | **this run** | **1:37.952 vs 1:44.721 (-6.77 s)**; ghost flying lap 1:37.643 |
| EVO Mount Panorama GP · 911 GT3 Cup (992) | 2 / 2 | none: too few laps (data.py needs 4) | — |
| EVO Kyalami GP · BMW M4 GT3 Evo | 1 / 3 | none: too few laps | — |

(The first three rows are from the 2026-12-02 run, not retrained here. Kyalami 296 has 14 timed laps now, against 12 usable when it was trained.) No DNFs in this run.

**Laguna Seca is too fast to believe.** RL beats the driver by 6.8 s and simlap's ideal by 2.3 s. Per corner, the biggest gains are where it carries 20-26 km/h more through C2, C4, C6 and C7 on a tighter apex. Two things in this environment make that possible, and neither is a bug in the limits check (max grip use 1.000):
- the envelope comes from 5 laps, and the track edges are the server's approximation for EVO (±5 m around the driven line), so a tighter apex costs nothing here;
- a point mass has no elevation, no weight transfer and no kerbs, and Laguna Seca has plenty of all three (the Corkscrew most of all).
Use the ghost to see the line, not as a target time. More laps at Laguna Seca (6 or more valid) and a real track width would firm it up.

**Pit exits** (`python -m laptrace_ml.pitout extract`, `pitout/`): Lime Rock (1 departure, driven to the line), Kyalami 296 (4 departures, synthetic merge onto the line), Laguna Seca MX-5 (1 departure, synthetic merge), Mount Panorama 992 (1 departure, driven to the line). None for Road America (no lap leaves the pits in the DB), AC Laguna Seca 911 GT3 RS or EVO Kyalami R8 (each has a pit lap, but none starts from a standstill in the pits). Mount Panorama has a pit-exit path but no RL model to hand over to. The follower still needs a live check in the game.

## Checks

**Python port vs simlap.rs**, same database, same laps (`check_simlap.py`; Rust from `GET /api/laps/{id}/sim` and `/sim/samples`):

| Combo | laps | line | lap Rust / Python | envelope max diff | speed max diff |
|---|---|---|---|---|---|
| evo-laguna_seca-gp-mazda_mx_5_nd_cup | 5 / 5 | lap / lap | 100217 / 100217 ms | 4.7e-07 m/s² | 1.2e-05 km/h |

**Environment vs simlap on the same line.** A hand-written driver (no learning) follows the reference line and chases 98 % of simlap's speed profile on that same line, with the same envelope (at 100 % it has no margin left for its own tracking error and goes off: the environment, like a real car, punishes asking for more than the grip). It should lap a little slower than simlap, never faster; the gap is the 2 % margin, its tracking error and coasting, which simlap does not model.

| Combo | simlap on the reference line | line-following driver in the environment | difference |
|---|---|---|---|
| Laguna Seca GP · Mazda MX-5 ND Cup | 1:42.437 | 1:45.311 | +2.8 % |

**Steering map** (`fit_car`): replaying the driver's own steering from his own state for 1.5 s, how far the car ends from where his did — against ignoring the steering altogether.

| Combo | gain | understeer u | lag | replay error | steering ignored | plain regression gain |
|---|---|---|---|---|---|---|
| Laguna Seca GP · Mazda MX-5 ND Cup | -0.1936 | 0.0006 | 0.15 s | 0.90 m | 1.98 m | -0.1698 |

**Limits (no exploit).** The environment cannot give more than the envelope; these numbers check it on each RL lap, and look at the places RL is faster than simlap's ideal at the same metre.

| Combo | max grip use | max lateral / limit | on the driver's own grip (floor) | time asking for more than the grip | top speed / fastest seen | past an edge (allowed) | faster than ideal | there: RL radius vs ideal's |
|---|---|---|---|---|---|---|---|---|
| Laguna Seca GP · Mazda MX-5 ND Cup | 1.000 | 1.000 | 1.5 % of the lap, up to 1.08× the envelope | 41.6 % | 180 / 180 km/h | 0.00 m (0.75 m) | 42 % of the lap, up to 24 km/h | 84 m vs 81 m |

## Laguna Seca GP · Mazda MX-5 ND Cup

Game `evo`. simlap: 5 valid laps, lap line. RL: 51 evaluations, best at update 960, 32.8 M steps (303 h of driving) in 15 min on NVIDIA GeForce RTX 5070 Ti. Laps start at 3185 m along the line (a straight where the driver's best was on the line). Track edges: approximate (built from driven laps); the driver's own valid laps are past them by more than 0.75 m for 0.0 % of samples.

![speed](evo-laguna_seca-gp-mazda_mx_5_nd_cup-speed.png)

Per corner. *Lap* columns: time over the corner's stretch (halfway from the previous apex to halfway to the next) within each full lap. *From the driver's state*: imitation and RL each driven over just that stretch, starting from the driver's best lap's state at its start, against his time over the same stretch. *What RL does*: against the driver's best lap — braking point, slowest speed, how far inside at the apex, speed 60 m after the corner.

| corner | radius | Driver | ideal | RL | RL gain | from the driver's state: driver / imitation / RL | what RL does differently |
|---|---|---|---|---|---|---|---|
| C1 (L) | 33 m | 16.08 | 15.55 | 15.49 | +0.60 | 16.09 / off / 15.67 | brakes 7 m later, apex 2.9 m wider, exit +8.7 km/h |
| C2 (R) | 58 m | 9.47 | 8.97 | 8.51 | +0.96 | 9.46 / off / 8.60 | no braking (the driver brakes), +20.7 km/h at the slowest point, apex 3.8 m tighter, exit +10.4 km/h |
| C3 (R) | 98 m | 9.90 | 9.54 | 9.58 | +0.33 | 9.90 / off / 9.62 | +3.3 km/h at the slowest point, apex 1.5 m wider, exit +5.4 km/h |
| C4 (L) | 49 m | 13.05 | 12.22 | 11.87 | +1.17 | 13.04 / off / 11.97 | brakes 15 m earlier, +21.3 km/h at the slowest point, apex 4.3 m tighter, exit +9.7 km/h |
| C5 (L) | 71 m | 12.05 | 11.39 | 11.45 | +0.60 | 12.06 / off / 11.69 | brakes (the driver does not), +2.3 km/h at the slowest point, apex 1.6 m tighter, exit +6.6 km/h |
| C6 (L) | 23 m | 8.29 | 7.68 | 6.90 | +1.39 | 8.29 / off / 7.29 | +25.9 km/h at the slowest point, apex 4.8 m tighter, exit +9.6 km/h |
| C7 (R) | 38 m | 4.45 | 4.34 | 3.90 | +0.55 | 4.43 / 4.64 / 4.51 | +25.9 km/h at the slowest point, apex 2.5 m tighter, exit +3.0 km/h |
| C8 (L) | 81 m | 6.58 | 6.52 | 6.52 | +0.06 | 6.58 / off / 6.67 | +5.7 km/h at the slowest point, apex 3.2 m tighter, exit -7.4 km/h |
| C9 (R) | 66 m | 7.76 | 7.52 | 7.51 | +0.25 | 7.78 / off / 7.57 | no braking (the driver brakes), +4.8 km/h at the slowest point, apex 2.5 m tighter |
| C10 (L) | 25 m | 17.09 | 16.50 | 16.22 | +0.86 | 17.09 / off / 15.94 | +10.2 km/h at the slowest point, apex 1.7 m tighter, exit +5.3 km/h |

![corners](evo-laguna_seca-gp-mazda_mx_5_nd_cup-corners.png)

![map](evo-laguna_seca-gp-mazda_mx_5_nd_cup-map.png)

![grip](evo-laguna_seca-gp-mazda_mx_5_nd_cup-grip.png)

![training](evo-laguna_seca-gp-mazda_mx_5_nd_cup-training.png)

