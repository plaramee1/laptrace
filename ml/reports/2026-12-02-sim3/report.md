# ML driver, sim3 — a drivable dynamic car, warm-started and curriculum-trained

Generated 2026-12-02 20:25 on the training PC. Part of #98. Reproduce with `ml/run_sim3.sh`. sim3 models: `~/laptrace-ml/models/2026-12-02-sim3`; sim2's fits: `~/laptrace-ml/models/2026-12-02-sim2`; phase-3 models: `~/laptrace-ml/models/2026-12-02`.

## Summary

**What changed since sim2.** sim2's bicycle car could not be driven: even the hand-written line follower spun it at 90 % of simlap's pace, and PPO never completed a lap. sim3 makes the car drivable, warm-starts the policy by imitating that line follower (DAgger), and trains PPO from there. **Result: dynamic-car policies that lap Kyalami and Lime Rock**, nominal and most held-out randomised cars (tables below). Road America (not part of the goal) still does not lap: neither the warm start nor PPO got past 1.2 km.

**Why sim2's car spun, and what sim3 changed** (each found by tracing the line follower's spins, all in `dynamics.py`):

1. *Brake balance.* sim2's fixed 62 % front locks the rear first once weight moves forward under braking (the ideal share at the envelope's full braking is ~70 % for the MX5). sim3 computes it per car so the fronts reach their limit first (MX5 70–73 %, 296 GT3 61 %).
2. *Axle grip sized to exactly the steady-corner share.* Any load transfer then made one axle bind before simlap's whole-car envelope, so a lift or a dab of brake mid-corner stepped the rear out. sim3 gives each axle 30 % margin (the envelope still caps the whole car every substep), plus tyre load sensitivity (grip ∝ load^0.7) and 10 % more rear grip than front.
3. *Rear traction capped by the brake table.* sim2 sized each axle's longitudinal grip as brake(v)/lat(v); brake(v) is thin where the driver seldom brakes (2–3 m/s² below 110 km/h at Lime Rock), so full gas gave ~0 acceleration there. Now at least 0.9 × the lateral grip.
4. *Envelope bins.* simlap's 10 km/h bins made the grip drop 5 % in one substep mid-corner; the car now reads a stepless version that is never above the table.
5. *Tyres and yaw inertia.* sim2's fit put the front and rear stiffness on the floor (18 /rad: peak slip near 14°) and the yaw inertia at 2–3.4×. sim3 holds the inertia at the physical value (Iz = m·a·b) and the tyres to a slick's range (≥ 28 /rad, peak ≲ 9°).

**The yaw-inertia question (task item 1) — honest answer: the inflated inertia was not standing in for a lag.** With the inertia at 1 and sim2's tyres, a tyre relaxation length (0–6 m), a steering-column lag (0–0.2 s), a dead time (0–100 ms) or a speed-dependent steering ratio each *raised* the held-out replay error. Only once the tyres are held to a slick's range does the fit pick a dead time: 67 ms on the 296 GT3, and on the MX5 the maximum allowed (it asked for 200 ms when allowed — no driver here could handle that, so it is capped at 67 ms). The relaxation length fits to 0 everywhere. The price: sim3's car replays the driver's steering worse than sim2's (held-out error Kyalami 1.10 m vs 0.70 m; the MX5 combos ~2.7 m vs ~1.4 m — worse than phase 3's steering map and than ignoring the steering). On the MX5 the replay cannot separate models anyway (on Road America "steering ignored" beats every model, sim2's included). My read: the MX5 steering channel carries little of what moves the car over 1.5 s, and the bicycle's steady-state steering map is the part that is wrong for it; sim2 got a lower replay error with a car nobody could drive.

**Line follower ≥ 95 % of simlap (target) — met on Kyalami only.** In the final cars: Kyalami 95.6 % (at 95 % pace), Lime Rock 94.3 % (at 98 % pace; 93.0 % at 95 %), Road America off at ~550 m at every pace. During development, with the dead time free up to 100 ms and before the MX5 column lag was refitted, the follower reached 95–96 % on Lime Rock and 94 % on Road America; the refit MX5 cars (67 ms dead time plus 60–100 ms column lag) are harder for it. It is also right at the edge at 98–100 %: a 0.01 % change in the car (the envelope-clip fix) flips Kyalami at 98 % from a lap to a DNF. In sim2's car it finishes nothing at any of these paces.

**Warm start (task item 2).** Behaviour cloning the phase-3 policy itself is useless here — it leaves the sim3 car within 90–200 m — so the student starts from phase 3's weights and imitates the line follower by DAgger at 93 % pace (at 98 % a slightly-worse copy had no margin: off at the same Kyalami corner every time). Kyalami's student laps 1:54.2 in 16 rounds; Lime Rock's needed 30 rounds (1:02.4); Road America's never lapped. The warm start is fragile: a policy that laps in one evaluation can leave the road at 250 m in the next one (a batch of 7 cars vs 1 car changes the GPU's arithmetic slightly, and the student sits close to the limit) — PPO is what makes it robust.

**Curriculum (item 3) — partly failed.** The speed governor (no gas above 70 % of simlap's speed, +10 % per lap completed) worked on Kyalami (0.7 → off in ~180 updates). On Lime Rock it was harmful: under the governor the MX5 left the road ~120 m from the start at every evaluation, so the governor never rose and three runs (one hour) were spent driving a governed car that the uncapped evaluation never saw — PPO only lost ground. Without the governor the same PPO took Lime Rock from 0–1/6 to 6/6 randomised cars finishing in 30 minutes. So the MX5 combos now train without it (`NOGOV` in `run_sim3.sh`); the randomisation ramp (50 % → 100 % of the ranges) only ran on Kyalami. Gating the governor on half the randomised cars finishing (first version) stalled it entirely.

**Transfer.** In the sim3 car, sim3's policies finish far more held-out randomised cars than phase 3's policy (which finishes none in this car). But they are slower than phase 3's point-car laps and the driver (Kyalami 2:00 vs his 1:51), and **on drive.py's replay of the driver's best lap their inputs are further from his than phase 3's** (Kyalami steer correlation 0.72 vs 0.94): the teacher is a line follower on the reference line, not the driver, and PPO's 30 minutes did not pull the lap time down. Whether that transfers better to the real game is open — that is the live check.

**Not done / to check.** No ghosts imported into the live DB (files only, in `ghosts/`). No live run. The MX5 dead time is capped, not fitted. The policies lap at 89 % (Kyalami) and 92 % (Lime Rock) of simlap's time; closing the gap to the driver needs either a faster teacher or much longer PPO.

## Lap times (nominal car)

Each lap starts on the same straight at the driver's speed. *Phase 3* = the 2026-12-02 policies in their point car; *phase 3 in sim3 car* = the same policy in the sim3 bicycle; *warm start* = bc.py's DAgger student before PPO; *sim3* = after PPO.

| Combo | Driver's best | simlap | phase 3 (point car) | phase 3 in sim3 car | warm start | sim3 | sim3 vs simlap |
|---|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 0:58.297 | 0:56.890 | 0:58.554 | DNF at 92 m | 1:02.414 | 1:02.133 | 91.6 % |
| Kyalami GP · Ferrari 296 GT3 | 1:51.261 | 1:46.976 | 1:48.057 | DNF at 203 m | DNF at 256 m | 2:00.057 | 89.1 % |
| lilski_road_america · ks_mazda_mx5_cup | 2:38.266 | 2:32.014 | DNF at 6186 m | DNF at 492 m | DNF at 554 m | DNF at 1227 m | — |

## Robustness: 20 held-out randomised cars

Drawn with a seed training never used (4242): grip ×0.93–1.07, steering gain ×0.85–1.15, added input lag 0–67 ms on top of the car's own dead time, telemetry noise on. One lap each from the same start.

| Combo | policy | car | finished | median lap | slowest | DNFs got (median) |
|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | phase 3 | point (its own) | 11/20 | 0:59.450 | 1:00.517 | 536 m |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | phase 3 | sim3 bicycle | 0/20 | DNF | DNF | 94 m |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | warm start | sim3 bicycle | 1/20 | 1:02.745 | 1:02.745 | 531 m |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim3 | sim3 bicycle | 12/20 | 1:02.365 | 1:03.633 | 405 m |
| Kyalami GP · Ferrari 296 GT3 | phase 3 | point (its own) | 5/20 | 1:48.906 | 1:50.647 | 2174 m |
| Kyalami GP · Ferrari 296 GT3 | phase 3 | sim3 bicycle | 0/20 | DNF | DNF | 181 m |
| Kyalami GP · Ferrari 296 GT3 | warm start | sim3 bicycle | 0/20 | DNF | DNF | 184 m |
| Kyalami GP · Ferrari 296 GT3 | sim3 | sim3 bicycle | 12/20 | 1:59.797 | 2:00.626 | 1533 m |
| lilski_road_america · ks_mazda_mx5_cup | phase 3 | point (its own) | 0/20 | DNF | DNF | 4959 m |
| lilski_road_america · ks_mazda_mx5_cup | phase 3 | sim3 bicycle | 0/20 | DNF | DNF | 495 m |
| lilski_road_america · ks_mazda_mx5_cup | warm start | sim3 bicycle | 0/20 | DNF | DNF | 519 m |
| lilski_road_america · ks_mazda_mx5_cup | sim3 | sim3 bicycle | 0/20 | DNF | DNF | 515 m |

The four corners of the randomisation box (sim3 / phase 3 in the sim3 car / phase 3 in its point car):

| Combo | least grip, slowest steering, +67 ms lag | least grip, quickest steering, +67 ms lag | most grip, slowest steering, no added lag | most grip, quickest steering, +67 ms lag |
|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | DNF / DNF / DNF | DNF / DNF / DNF | 1:02.238 / DNF / DNF | DNF / DNF / DNF |
| Kyalami GP · Ferrari 296 GT3 | 1:59.475 / DNF / DNF | DNF / DNF / DNF | 2:00.915 / DNF / 1:54.223 | DNF / DNF / DNF |
| lilski_road_america · ks_mazda_mx5_cup | DNF / DNF / DNF | DNF / DNF / DNF | DNF / DNF / DNF | DNF / DNF / DNF |

## drive.py replay of the driver's best lap

`drive replay --lap best`: his best lap played to the policy as live telemetry; its inputs compared with his at the same moment (the car does not respond to the policy). Lower is closer.

| Combo | model | frames | steer error (mean abs) | steer correlation | same steering side | brakes when he brakes | flat when he is flat | gas / brake error |
|---|---|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | phase 3 | 1749 | 0.0203 (his spread 0.059) | 0.886 | 0.971 | 0.771 | 0.951 | 0.08 / 0.01 |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim3 | 1749 | 0.0314 (his spread 0.059) | 0.509 | 0.866 | 0.857 | 0.410 | 0.45 / 0.06 |
| Kyalami GP · Ferrari 296 GT3 | phase 3 | 3324 | 0.0458 (his spread 0.177) | 0.942 | 0.956 | 0.967 | 0.966 | 0.07 / 0.04 |
| Kyalami GP · Ferrari 296 GT3 | sim3 | 3338 | 0.1004 (his spread 0.179) | 0.715 | 0.822 | 0.934 | 0.633 | 0.30 / 0.09 |
| lilski_road_america · ks_mazda_mx5_cup | phase 3 | 4748 | 0.0143 (his spread 0.043) | 0.933 | 1.000 | 0.976 | 0.976 | 0.06 / 0.01 |
| lilski_road_america · ks_mazda_mx5_cup | sim3 | 4748 | 0.0368 (his spread 0.043) | -0.050 | 0.762 | 0.636 | 0.743 | 0.30 / 0.07 |

## The car

**Line-follower check**: env.py's hand-written driver (bc.py's teacher) chasing simlap's own speed profile at 95 / 98 / 100 % on the reference line, in sim2's car and in sim3's. Lap time as a share of simlap's (higher is better; ≥ 95 % was the target).

| Combo | car | 95 % pace | 98 % pace | 100 % pace |
|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim2 | DNF at 1610 m | DNF at 505 m | DNF at 1504 m |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim3 | 93.0 % (1:01.164) | 94.3 % (1:00.326) | DNF at 491 m |
| Kyalami GP · Ferrari 296 GT3 | sim2 | DNF at 660 m | DNF at 668 m | DNF at 664 m |
| Kyalami GP · Ferrari 296 GT3 | sim3 | 95.6 % (1:51.893) | DNF at 2049 m | DNF at 2023 m |
| lilski_road_america · ks_mazda_mx5_cup | sim2 | DNF at 1279 m | DNF at 598 m | DNF at 595 m |
| lilski_road_america · ks_mazda_mx5_cup | sim3 | DNF at 565 m | DNF at 599 m | DNF at 534 m |

**Steering response**, replaying the driver's own steering from his own state for 1.5 s (held-out laps; lower is better):

| Combo | sim3 bicycle | sim2 bicycle | phase 3 map | steering ignored |
|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 2.71 m | 1.46 m | 2.24 m | 2.32 m |
| Kyalami GP · Ferrari 296 GT3 | 1.10 m | 0.70 m | 1.35 m | 2.62 m |
| lilski_road_america · ks_mazda_mx5_cup | 2.70 m | 1.37 m | 2.07 m | 1.65 m |

| Combo | car | wheel angle per steer unit | cornering stiffness front / rear | yaw inertia factor | dead time | relaxation length | column lag | brake front | axle margin / load exp. / rear margin |
|---|---|---|---|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim2 | -0.634 rad | 18 / 18 /rad | 2.0 | 0 ms | 0.0 m | 0 ms | 62 % | 0.00 / 1.0 / 0.08 |
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | sim3 | -0.602 rad | 28 / 38 /rad | 1.0 | 66 ms | 0.0 m | 100 ms | 70 % | 0.30 / 0.7 / 0.10 |
| Kyalami GP · Ferrari 296 GT3 | sim2 | -0.420 rad | 18 / 29 /rad | 2.6 | 0 ms | 0.0 m | 0 ms | 62 % | 0.00 / 1.0 / 0.08 |
| Kyalami GP · Ferrari 296 GT3 | sim3 | -0.262 rad | 37 / 68 /rad | 1.0 | 66 ms | 0.0 m | 0 ms | 61 % | 0.30 / 0.7 / 0.10 |
| lilski_road_america · ks_mazda_mx5_cup | sim2 | -0.621 rad | 18 / 18 /rad | 3.4 | 0 ms | 0.0 m | 0 ms | 62 % | 0.00 / 1.0 / 0.08 |
| lilski_road_america · ks_mazda_mx5_cup | sim3 | -0.454 rad | 28 / 28 /rad | 1.0 | 66 ms | 0.0 m | 60 ms | 73 % | 0.30 / 0.7 / 0.10 |

**Limits (no exploit)** on sim3's nominal lap: the envelope caps the whole car every substep.

| Combo | max grip use | max lateral / limit | time asking for more than the grip | max body slip | top speed |
|---|---|---|---|---|---|
| rt_lime_rock_park no_chicane · ks_mazda_mx5_cup | 1.003 | 1.000 | 9.3% | 5.6° | 177 km/h |
| Kyalami GP · Ferrari 296 GT3 | 1.000 | 0.904 | 1.2% | 1.2° | 229 km/h |
| lilski_road_america · ks_mazda_mx5_cup | 1.000 | 1.000 | 13.8% | 19.2° | 185 km/h |

## rt_lime_rock_park no_chicane · ks_mazda_mx5_cup

Warm start: DAgger round 20 kept (nominal lap 1:02.414, randomised 1/6). PPO: best evaluation at update 500 of 640, 30 min on NVIDIA GeForce RTX 3070 Ti.

![speed](ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup-speed.png)


## Kyalami GP · Ferrari 296 GT3

Warm start: DAgger round 14 kept (nominal lap 1:54.207, randomised 3/6). PPO: best evaluation at update 420 of 420, 30 min on NVIDIA GeForce RTX 3070 Ti.

Speed governor evaluations (share of simlap's speed): 0.70 at update 20 (DNF), 0.70 at update 40 (DNF), 0.70 at update 60 (DNF), 0.70 at update 80 (DNF), 0.70 at update 100 (lap), 0.80 at update 120 (lap), 0.90 at update 140 (lap), 1.00 at update 160 (DNF), 1.00 at update 180 (lap).

![speed](evo-kyalami-gp-ferrari_296_gt3-speed.png)


## lilski_road_america · ks_mazda_mx5_cup

Warm start: DAgger round 24 kept (nominal lap DNF, randomised 0/6). PPO: best evaluation at update 540 of 980, 30 min on NVIDIA GeForce RTX 3070 Ti; Kink curriculum at 4270 m.

![speed](ac-lilski_road_america-default-ks_mazda_mx5_cup-speed.png)


_Report built in 0.0 min._
