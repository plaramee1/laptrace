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
