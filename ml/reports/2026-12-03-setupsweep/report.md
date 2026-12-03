# Setup suggestions from the simulated car (#248)

Each setup part the sim3 car models, a step or two either side, lapped by the sim3 RL policy on the nominal car and 12 held-out randomised cars (paired: the same car with and without the change), by the line follower, and by simlap's optimal lap where the change moves the limits. A change counts from max(0.1 s, 3 x the noise floor); the floor is what a 0.1 % grip change does. Reproduce with `python -m laptrace_ml.setupsweep --run <sim3 run>` (see the module docstring).

## Findings

- **No suggestion clears the bar on either combo.** Nothing gains 0.1 s with the RL driver, the line follower and the optimal lap agreeing.
- **Brake bias does nothing in this model** (under 0.01 s for ±4 %, both combos). The sim3 car caps the whole car's braking at the envelope every substep, and its fitted balance already locks the fronts first; bias only shows as lock-ups, which the drivers here avoid. A real bias change works through lock-ups and turn-in rotation the model does not have.
- **Downforce at Kyalami is disputed.** More wing: optimal lap −0.15 s per step, line follower −0.16 s; RL driver +0.11 s (it laps at 88 % of the optimal pace, so it gains top speed from less drag and does not use the extra grip). If anything is worth a live try it is +1 wing, but the per-step grip and drag are assumed figures.
- **Balance toward more rear grip costs the MX-5 at Lime Rock its finishes** (±2 steps: 3–4 of 13 cars finish, vs 8 on the current car): the policy is tuned to the car's present balance. At Kyalami ±2 steps move under 0.1 s.
- **The RL driver is not a good judge of grip.** At Kyalami it gets *faster* with 2 % less grip (−0.19 s) while the optimal lap is 0.69 s slower. That is why grip is only reported as what it is worth (from the optimal lap: 0.34 s per 1 % at Kyalami, 0.18 s at Lime Rock), never as a direction.
- What would make this useful: a driver at the limit (the policy is 8–12 % off it) and a balance model with roll stiffness per axle; both are beyond this sweep.

## rt_lime_rock_park no_chicane · ks_mazda_mx5_cup

RL driver 62.133 s (8/13 cars finished), optimal lap 57.331 s, line follower at 0.95 pace 61.164 s. Noise floor 0.003 s, bar 0.10 s. 13.4 min on NVIDIA GeForce RTX 3070 Ti.

**Nothing worth more than 0.10 s that the drivers agree on.**

1 % of tyre grip is worth 0.18 s a lap (pressures: what is at stake, not a direction).

| Setting | Change | RL driver (median, paired) | cars agreeing | finished | line follower | optimal lap | confidence |
|---|---|---|---|---|---|---|---|
| Brake bias | -4 % front | -0.00 s | 6/8 | 9/13 | +0.00 s | — | noise |
| Brake bias | -2 % front | -0.00 s | 5/8 | 8/13 | +0.00 s | — | noise |
| Brake bias | +2 % front | +0.00 s | 6/8 | 8/13 | -0.00 s | — | noise |
| Brake bias | +4 % front | +0.00 s | 6/8 | 8/13 | -0.00 s | — | noise |
| Anti-roll bars / springs | -2 (toward the front grip) | +0.03 s | 3/3 | 3/13 | — | — | low |
| Anti-roll bars / springs | -1 (toward the front grip) | +0.03 s | 4/6 | 7/13 | +0.17 s | — | noise |
| Anti-roll bars / springs | +1 (toward the rear grip) | +0.06 s | 6/7 | 9/13 | -0.06 s | — | noise |
| Anti-roll bars / springs | +2 (toward the rear grip) | +0.15 s | 3/3 | 4/13 | -0.10 s | — | low |
| Tyre pressures | -2 % grip | +0.05 s | 7/7 | 9/13 | +0.19 s | +0.36 s | noise |
| Tyre pressures | -1 % grip | +0.03 s | 8/8 | 10/13 | +0.08 s | +0.17 s | noise |
| Tyre pressures | +1 % grip | -0.03 s | 8/8 | 9/13 | -0.07 s | -0.19 s | noise |
| Tyre pressures | +2 % grip | -0.03 s | 8/8 | 10/13 | -0.13 s | -0.57 s | noise |

Caveats:

- The car is the sim3 model fitted to your laps: a bicycle (one front and one rear axle) capped by the limits your own laps show. It changes how the driver gets to the limit, not the limit itself (except downforce).
- The driver is the sim3 policy trained on today's car. It has not adapted to the change, so a change that needs a different driving style looks worse here than it would after a few laps.
- Steps are model steps, not clicks. Try a suggestion one or two clicks at a time and check it on 'What each setup change did' after 5+ laps.
- The policy laps at 92 % of the optimal lap's pace (62.1 s vs 57.3 s): it is not at the limit, so gains that only show at the limit can hide.

## Kyalami GP · Ferrari 296 GT3

RL driver 120.057 s (10/13 cars finished), optimal lap 105.818 s, line follower at 0.95 pace 111.893 s. Noise floor 0.009 s, bar 0.10 s. 33.1 min on NVIDIA GeForce RTX 3070 Ti.

**Nothing worth more than 0.10 s that the drivers agree on.**

1 % of tyre grip is worth 0.34 s a lap (pressures: what is at stake, not a direction).

| Setting | Change | RL driver (median, paired) | cars agreeing | finished | line follower | optimal lap | confidence |
|---|---|---|---|---|---|---|---|
| Brake bias | -4 % front | -0.00 s | 10/10 | 10/13 | -0.00 s | — | noise |
| Brake bias | -2 % front | -0.00 s | 8/10 | 10/13 | -0.00 s | — | noise |
| Brake bias | +2 % front | +0.00 s | 9/10 | 10/13 | -0.00 s | — | noise |
| Brake bias | +4 % front | +0.00 s | 10/10 | 10/13 | +0.00 s | — | noise |
| Anti-roll bars / springs | -2 (toward the front grip) | -0.09 s | 9/9 | 9/13 | +0.00 s | — | noise |
| Anti-roll bars / springs | -1 (toward the front grip) | -0.04 s | 9/9 | 9/13 | +0.00 s | — | noise |
| Anti-roll bars / springs | +1 (toward the rear grip) | +0.04 s | 9/9 | 10/13 | +0.00 s | — | noise |
| Anti-roll bars / springs | +2 (toward the rear grip) | +0.08 s | 10/10 | 11/13 | -0.00 s | — | noise |
| Rear wing | -2 steps | -0.23 s | 10/10 | 10/13 | +0.34 s | +0.31 s | low |
| Rear wing | -1 step | -0.12 s | 10/10 | 10/13 | +0.13 s | +0.14 s | low |
| Rear wing | +1 step | +0.11 s | 9/9 | 10/13 | -0.16 s | -0.15 s | low |
| Rear wing | +2 steps | +0.22 s | 9/9 | 10/13 | -0.30 s | -0.29 s | low |
| Tyre pressures | -2 % grip | -0.19 s | 10/10 | 10/13 | +0.04 s | +0.69 s | low |
| Tyre pressures | -1 % grip | -0.09 s | 10/10 | 10/13 | +0.03 s | +0.34 s | noise |
| Tyre pressures | +1 % grip | +0.08 s | 9/9 | 10/13 | -0.01 s | -0.34 s | noise |
| Tyre pressures | +2 % grip | +0.16 s | 9/9 | 10/13 | -0.03 s | -0.65 s | low |

Caveats:

- The car is the sim3 model fitted to your laps: a bicycle (one front and one rear axle) capped by the limits your own laps show. It changes how the driver gets to the limit, not the limit itself (except downforce).
- The driver is the sim3 policy trained on today's car. It has not adapted to the change, so a change that needs a different driving style looks worse here than it would after a few laps.
- Steps are model steps, not clicks. Try a suggestion one or two clicks at a time and check it on 'What each setup change did' after 5+ laps.
- The policy laps at 88 % of the optimal lap's pace (120.1 s vs 105.8 s): it is not at the limit, so gains that only show at the limit can hide.
- Downforce and drag per wing step are assumed figures; the direction is more telling than the size.
