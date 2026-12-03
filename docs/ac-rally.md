# Assetto Corsa Rally: telemetry (#76)

Status: **read from the game's files, not yet checked in a live session.** AC Rally
had never been started on the PC it was read on (`LastPlayed 0` in its
appmanifest). Everything below comes from reading the installed files; nothing was
run, and nothing in the game folder or its Proton prefix was written.

## What is installed

| | |
|---|---|
| Path | `<steamapps>/common/Assetto Corsa Rally` |
| Steam app id | 3917090, build 26756580 (depot 3917093) |
| Engine | Unreal Engine 5 (`Engine/`, `acr/Content/Paks/*.pak/.ucas/.utoc`) |
| Executable | `acr/Binaries/Win64/acr.exe` (199 MB). The manifest calls it `acr-Win64-Shipping.exe`; on disk it is `acr.exe`. No PDB is shipped. |
| Config / docs | None in the install: the only loose ini is `Engine/Config/StagedBuild_acr.ini`. No shared-memory or UDP readme. |
| Proton prefix | `steamapps/compatdata/3917090` exists but holds only the default `AppData/Local/{Microsoft,Temp}`: no game settings yet. |

`<steamapps>` is your Steam library's steamapps folder (by default
`~/.local/share/Steam/steamapps`); `~/laptrace` is the default folder laptrace is built in.

## Telemetry: Kunos `acpmf_*` shared memory, written by the game itself

**It publishes the same three sections AC and ACC do, under the same names.**
UTF-16 strings in `acr.exe` (file offsets):

```
0x9ea1b20  AssettoCorsa                 (log category used by the two errors below)
0x9ea1b30  CreateFileMapping failed
0x9ea1b50  MapViewOfFile failed
0x9ea1b68  Local\acpmf_static
0x9ea1b90  Local\acpmf_graphics
0x9ea1bc0  Local\acpmf_physics
```

No `acevo_pmf_*` (EVO's names), no `SPageFile*` type names. Searched as well, and not
found or unrelated: UDP telemetry settings (none; `ServerHost`/`ServerPort` and
`bEnableSharedMemoryDataTransfer` at 0xa094b60–0xa094b90 belong to the Houdini Engine
plugin), MoTeC (none), SimHub (none). The writer is a UObject class
`USharedMemoryWriter` / `USharedMemoryWriterInterface` (0x9c58d28, 0x97ca068 UTF-16).

### Page sizes (the `CreateFileMappingW` calls)

The three strings are referenced from one function at VA `0x146271250` (the writer's
constructor), which calls a helper at `0x1462891d0` →
`CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, size, name)` then
`MapViewOfFile(FILE_MAP_ALL_ACCESS)`:

| Section | Size | Call site | Same as |
|---|---|---|---|
| `acpmf_static` | `0x334` = 820 B | `0x1462712ba mov edx,0x334` | ACC `SPageFileStatic` |
| `acpmf_graphics` | `0x610` = 1552 B | `0x1462712e5 mov edx,0x610` | ACC `SPageFileGraphic` up to 1552 (ACC 1.8 is 1588) |
| `acpmf_physics` | `0x320` = 800 B | `0x146271310 mov edx,0x320` | ACC `SPageFilePhysics` (exactly) |

The constructor maps them unconditionally; no setting was found that turns them off.

### What the game writes into each page

Read from the writer's three methods (interface vtable `0x149c5e120`: graphics+static
`0x1462a5c30`, physics `0x1462a6600`, physics reset `0x1462a6fa0`). Each builds the
page in a zeroed stack buffer and copies it to the mapping in one go.

**physics** (800 B): ACC's layout, nearly every field filled. Offsets match laptrace's
ACC/AC constants exactly:

| Off | Field | Source in code |
|---|---|---|
| 0 | packetId | counter, +1 per write |
| 4 / 8 | gas / brake | (brake = 1.0 when a flag is set) |
| 12 | fuel | double → float |
| 16 | gear | int, **encoding unverified** (laptrace assumes AC's 0 = R, 1 = N) |
| 20 | rpms | rad/s × 9.5493 |
| 24 | steerAngle | |
| 28 | speedKmh | m/s × 3.6 |
| 32 / 44 | velocity[3] / accG[3] | |
| 56 / 72 / 88 / 104 | wheelSlip / wheelLoad / wheelsPressure / wheelAngularSpeed [4] | |
| 152 / 184 | tyreCoreTemperature / suspensionTravel [4] | |
| 200 / 204 | drs (0) / tc (TC level as float) | |
| 208–216 | heading, pitch, roll | |
| 252 / 264 | abs (ABS level as float) / autoShifterOn | |
| 288 / 292 | airTemp / roadTemp (mean of the four contact patches) | |
| 296 | localAngularVel[3] | |
| 308 | finalFF | |
| 348 / 364 | brakeTemp[4] / clutch | |
| 420 / 468 / 516 | tyreContactPoint / Normal / Heading [4][3] | |
| 564 / 568 | brakeBias / localVelocity[3] | |
| 588 | currentMaxRpm | |
| 592–656 | mz, fx, fy, slipRatio, slipAngle [4] | |
| 696 / 712 / 716 | tyreTemp[4] / waterTemp / brakePressure[4] | |
| 740 / 756 | padLife / discLife [4] | × 0.001 |
| 772–780 | ignitionOn, starterEngineOn, isEngineRunning | |
| 784–796 | kerb / slip / g / abs vibrations | |

Zero: tyreWear, tyreDirtyLevel, camber, carDamage, numberOfTyresOut, pitLimiter,
rideHeight, turbo, tyre surface temps I/M/O, ERS/KERS, P2P.

**static** (820 B): ACC layout, only four fields written, once per stage:

| Off | Field | Source |
|---|---|---|
| 68 | carModel | car name string |
| 134 | track | two names joined with a space (location and stage) |
| 200 | playerName | |
| 520 | trackSPlineLength | stage length, cm × 0.01 = **metres** |

smVersion, acVersion, maxRpm, maxFuel, sectorCount, trackConfiguration: zero / empty.

**graphics** (1552 B): almost empty. Only:

| Off | Field | Source |
|---|---|---|
| 0 | packetId | counter |
| 12 | currentTime (wchar[15]) | the stage clock, `%02i:%02i.%03i` (format string at 0x9ea72b8) |
| 156 | distanceTraveled | cm × 0.01 = metres |
| 256 | carCoordinates[0][3] | the player's world position; Unreal units as far as the code shows (cm, Z up) |

`status` stays **0 (AC_OFF)**, there is no completedLaps, no int timers
(iCurrentTime etc.), no normalizedCarPosition, no session type, no other cars. The
page is only written while a car is being driven (the writer skips it otherwise), so
its packetId stops moving in menus.

### How laptrace reads it (this PR)

- **Bridge:** `--game rally` opens `Local\acpmf_*` (as `--game acc` would) and tags the
  packets game 4, so the server knows which layout to use.
- **Server (`crates/server/src/rally.rs`):** physics and static through the ACC/AC
  decoders (with a size check); graphics decoded by hand: status is set to live
  whenever a graphics packet arrives, the stage clock is parsed from the text, the
  position along the stage is distanceTraveled / stage length, and the coordinates are
  converted from Unreal (X forward, Y right, Z up, cm) to AC's (x, y up, z) in metres.
- **Stage = one lap:** `rally::Stages` counts a stage as finished when the car comes
  within 5 m of the stage length, or the clock stands still for ~1 s past 97% of the
  stage. That ticks the lap counter, so the existing recorder stores the run start to
  finish as one lap with game `rally`. The clock going back to zero (restart, next
  stage) starts a new run. No schema change: every `rally` lap is a stage run.

### What still needs a live session

1. Does `acr.exe` actually create the sections under Proton? (It should: the bridge
   opens the same names for AC/ACC.) `/api/raw` should show lengths 800 / 1552 / 820.
2. Gear encoding at physics @16 (R / N / 1st).
3. Units of carCoordinates @256: if the live map is 100× too small or too big, change
   `rally::COORD_SCALE`.
4. Whether distanceTraveled is distance **along the stage** (what the stage counter
   assumes) or an odometer. If it is an odometer, the finish needs another signal.
5. Whether the clock stops at the finish line (the fallback finish rule relies on it).
6. Splits (the game has `NumberOfSectors` per stage in its UI data, but writes none
   to shared memory), surface type, pace notes, co-driver: next steps, not here.

## First drive: what to do

1. **Proton:** in Steam → Assetto Corsa Rally → Properties → Compatibility, pick
   the GE-Proton build EVO runs on (GE-Proton11, the one that works for a UE5 DX12
   game on the same PC). If the game does not start, try Proton Experimental. Note which
   worked in #76.
2. **Bridge:** start it the way EVO's is started (README, "Starting the bridge with
   EVO"), with AC Rally's prefix `compatdata/3917090`:

   ```
   mkdir -p <steamapps>/compatdata/3917090/pfx/drive_c/laptrace && cp ~/laptrace/target/x86_64-pc-windows-gnu/release/laptrace-bridge.exe $_/
   ```

   (from a build of this branch or later: an older bridge does not know
   `--game rally`). Then in Steam → Assetto Corsa Rally → Properties → Launch
   options (one line; add `PROTON_ENABLE_WAYLAND=1` if EVO needed it, which it did):

   ```
   PROTON_REMOTE_DEBUG_CMD='<steamapps>/compatdata/3917090/pfx/drive_c/laptrace/laptrace-bridge.exe --game rally --wait-for acr.exe,acr-Win64-Shipping.exe' PROTON_ENABLE_WAYLAND=1 %command%
   ```

   The server needs a build of this branch or later (an older one drops game-4
   packets), and no other change.
3. **Check during a short stage:** `http://localhost:8420/api/raw` should show page
   lengths 800 / 1552 / 820, and `/api/live` should show `game: "rally"`, speed, rpm,
   gear, the stage clock in `graphics.current_time` and `graphics.norm_pos` rising
   from 0 to 1. The bridge log should say `opened Local\acpmf_physics` (and
   graphics, static).
4. **After the finish:** the server log should print
   `laptrace-server: lap 1 <ms> valid=true (Timed)` once, and the run should be
   listed under game `rally` with the stage name as the track.
5. Report back: the gear labels, whether the map is the right size and way round,
   and whether the stage was recorded once with the right time.

## Stages page (#76)

`#/stages` lists every stage with a finished run; a stage's page has its runs
(fastest first) with the stage clock at each split, and compares two runs (A = best,
B = latest by default) on run A's line with the time delta by distance.

- **Server:** `crates/server/src/rallystage.rs`, `GET /api/stages` and
  `GET /api/stages/runs?track=&layout=&every=`. Splits are read from each run's
  samples (distance = pos × stage length), every 10% of the stage, or every
  `every` metres (the page offers 1 km). Purple = the fastest time between two splits
  over the valid runs.
- **Laps list:** rally groups say "run", link to their stage, and have no "vs ideal" /
  "vs sim" (those build a loop lap). Other loop-only pages were left as they are.
- **Fake feed:** `FAKE_SPEEDUP=8 FAKE_PORT=<udp> cargo run -p laptrace-server --release
  --example fake_rally` drives two fake stages (gravel, tarmac) in turn, two runs each,
  some with a moment past half distance.

### Surface (TODO)

The game does not publish the surface: nothing in the three pages names it, and the
static page has only the car, the stage name, the player and the length. It could
come from the stage name once the real names are known (a table of stage → surface),
or from the physics (tyre slip / load patterns) once there are real runs to learn
from. Not done: the Stages page shows no surface yet.

### Still needs a real drive

1. Splits assume `distanceTraveled` is distance **along the stage** (as the finish
   rule does). If it is an odometer, splits and the compare drift with every
   off-line moment.
2. The route map assumes `carCoordinates` in cm (see `COORD_SCALE`); the map is
   drawn from the recorded x/z, so a wrong scale shows only as wrong distances
   between split dots, not a wrong shape.
3. That a restart before the finish leaves no run behind (the recorder drops it),
   and that the next stage starts a new run when the clock goes back to 0.
