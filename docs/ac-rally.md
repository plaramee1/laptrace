# Assetto Corsa Rally: telemetry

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
| 256 | carCoordinates[0][3] | the player's world position, **in AC's frame and units (x, y up, z; metres)**: proven from the first real run (lap 108), see "Map and damage fix" below |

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
3. ~~Units of carCoordinates @256~~: settled by lap 108 (metres, AC's frame).
4. ~~Whether distanceTraveled is distance along the stage or an odometer~~: along
   the stage (lap 108, see "Distance, start and finish" below).
5. ~~Whether the clock stops at the finish line~~: it does (lap 108's last 111
   samples hold 9:29.967 while the car rolls on 35 m).
6. Splits (the game has `NumberOfSectors` per stage in its UI data, but writes none
   to shared memory): laptrace makes its own, see the Stages page and "Live stage
   delta"; surface: from the game's file list, see "Surface".

## First drive: what to do

1. **Proton:** in Steam → Assetto Corsa Rally → Properties → Compatibility, pick
   the GE-Proton build EVO runs on (GE-Proton11, the one that works for a UE5 DX12
   game on the same PC). If the game does not start, try Proton Experimental. Note which
   worked.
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

## Stages page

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

### Surface

The game does not publish the surface in shared memory, but its file list does.
`Manifest_UFSFiles_Win64.txt` (the one the launcher reads) names each level's road
materials under `acr/Content/Environments/<Level>/`: `AsphaltMaterial(Instances)/MI_MunsterAsphalt1…`,
`GravelMaterial(Instances)/MI_LoutrakiGravel…`, `TrackMaterials/MI_SwedenS1_SnowTrack`,
`TrackTextures/Snow_Road_…`. `crates/server/src/rallysurface.rs` counts them per level
(one per `.uasset`, service parks left out): a snow track material wins, else the more
named of asphalt and gravel, with the other as a mix when it is at least a fifth. A level
with no road material of its own uses its rally's shared folder (`SwedenShared`,
`AlsaceShared`). Build 26756580 gives:

| Location | Surface | Read from |
|---|---|---|
| Monte Carlo: La Bollène, Sisteron | tarmac | their own asphalt materials |
| Alsace: Munster, Saverne | tarmac | their own asphalt materials |
| Alsace: Col du Charbonnier | tarmac | `AlsaceShared` (no level of its own) |
| Greece: Loutraki | gravel | its gravel materials |
| Greece: Elatia | gravel + tarmac | 46 gravel and 16 asphalt road materials |
| Sweden: Värgåsen | snow | `MI_SwedenS1_SnowTrack` |
| Sweden: Fredriksberg | snow | `SwedenShared` (snow road mask) |
| Wales: Hafren North, Hafren South | gravel | their gravel materials |
| Livigno: Ice driving school | snow | `MI_LivignoSnowTrack` (laptrace's table said ice) |

All twelve locations are read from the game. Without the manifest, or for a location
with no road material at all, the surface is laptrace's table (the real event's), shown
with a "?" and a tooltip saying so. A recorded stage name that matches no location
(rallylaunch.rs's matching) shows "unknown". Cut and full variants share their
location's surface. Shown on the Stages list, a stage's page and the launcher's cards.

### Distance, start and finish (lap 108)

`distanceTraveled` is the distance **along the stage**, not an odometer: in lap 108 it
goes back 590 times, by 112 m in all: 13 m while reversing at 2:14 (gear R), 59 m at
5:35 standing still (a reset onto the road) and 27 m at 0:43 at 76 km/h. An odometer
never goes back. Per 10% of the spline it moves 1 077 m while the speed integral moves
1 065–1 133 m, so it tracks the road.

The stage's spline is longer than the timed stage: the first eight samples are 0, then
it jumps to 93.5 m (the car placed), the car rolls to **224 m** with the clock at 0, and
the clock stops at **10 432 m** of 10 773.6 m (342 m short of the spline's end; the car
rolls on to 10 468 m). So:

- **Finish rule:** "within 5 m of the stage length" never fires, and the stopped-clock
  rule (from 97%) only did because the car rolled on to 97.2%. It now counts from 90%.
- **Splits** (Stages page and live) are spread from the clock's start to its stop as
  the runs show them (`rallystage::run_span`), not over the spline: lap 108's 10% splits
  are every 1 020.8 m from 224 m. Labels count from the start line.
- Nothing else needed fixing: splits and the compare already used the distance along
  the stage.

### Still needs a real drive

1. ~~Odometer or distance along the stage~~: along the stage (above).
2. ~~The route map assumes `carCoordinates` in cm~~: they are metres in AC's frame
   (lap 108, below).
3. That a restart before the finish leaves no run behind (the recorder drops it),
   and that the next stage starts a new run when the clock goes back to 0.
4. That the 90% stopped-clock finish fires on a stage where the car stops right at the
   flying finish (lap 108 rolled on), and that a pause mid-stage does not stop the clock
   past 90% for a second (the graphics page is not written while not driving, so it
   should not).

## Live stage delta

While a stage is driven, the pit wall (above the board), the dash (under the times), the
phone dash (above the times, the last splits only) and the overlay (with its Sectors
widget) show a strip: the **distance to the finish**, then one cell per split with the
stage clock when it was passed and the delta to the best run there, coloured
**purple** (the fastest that segment has been driven, any valid run), **green** (faster
than the best run's segment) or **yellow** (slower). The "vs best" number on all four is
the **delta to the best run by distance**, and best / predicted are the run's.

- **Server:** `crates/server/src/rallylive.rs`, sent as `rally` in `/api/live` and
  `/ws/live`. The reference is the player's fastest valid run of this stage in this car,
  else in any car (the strip says which car). It loads with the loop reference when the
  stage or car changes and after every stored run. Splits are timed the first time the
  distance passes them (interpolated between frames); reversing back over a split does
  not time it again; the finish split is the run's time; the clock going back to 0
  clears them.
- **No run of the stage yet:** no delta, splits every 10% of the spline, and the
  distance to go is to the spline's end (shown with "~": on Loutraki that is 342 m past
  the finish).
- **Web:** `web/src/rallylive.ts` (+ `.css`, `.test.ts`), hooked into pitwall.ts,
  dash.ts, phone.ts and overlayhud.ts.
- **Check without the game:** copy the database, then on the test server's UDP port
  `REPLAY_DB=copy.db REPLAY_LAP=108 cargo run -p laptrace-server --release --example replay_rally`.

To check on the next drive: the strip follows the car, splits turn colour as they are
passed, the distance to go reaches about 0 at the flying finish, and the finish split
shows the stage time.

## Launcher: the AC Rally tab

`#/rally/launch` (Drive → **AC Rally** tab): pick a stage and a car, press **DRIVE**.

- **Server:** `crates/server/src/rallylaunch.rs`, `GET /api/rally/launch` (catalogue, recent
  runs, whether a game is running) and `POST /api/rally/launch {stage, car}` (starts the game).
- **Web:** `web/src/rallylaunch.ts` (+ `.css`, `.test.ts`).

### Where the stages and cars come from

AC Rally's content is in IoStore paks whose data is compressed (Oodle), so no data table
(`DT_Tracks`, `DT_Cars`), localised name (`Game.locres`) or picture can be read. The
paks' directory index (`*.utoc`) is encrypted too. What *is* readable is
`Manifest_UFSFiles_Win64.txt` in the game folder: the packager's list of every file
inside the paks (102,400 lines in build 26756580). From it:

| | Read from |
|---|---|
| Locations | `acr/Content/Levels/<Level>.umap` (11 stage levels; service parks, menu and test levels are ignored) |
| Stage variants | the lobby pictures `Data/UITextures/Tracks/LobbyImages/SingleStage/<Folder>/T_<variant>_Lobby`: 64 in this build. Coded names become words (`Vargasen_C1F` → "Cut 1, forward", `FullReverse` → "Full, reverse"); named ones are split (`PraDAlart` → "Pra d'Alart") |
| Cars | `acr/Content/Vehicles/<Group>/<Car>/`: 22 cars in 10 groups |

laptrace's own tables (in `rallylaunch.rs`) add what the manifest cannot say: which
picture folder belongs to which level, the rally's name, a fallback **surface** (the
real event's; the surface shown is read from the game's road materials where the
manifest names them, see "Surface" above), and the cars' display names. A folder not in the table is
still listed, under its own name split into words; a location whose level is gone from
the manifest is dropped. Col du Charbonnier (Alsace) has lobby pictures but no level of
its own; it is listed from its pictures. Without the manifest, the static tables are
listed as they are and the page says so.

Pictures: none. The game's stage and car art is inside the paks, and the loose
`acr/Content/LiveryTemplates/*/<car>_Body.png` files are 4096² paint templates, not car
pictures. Cards show initials on a band tinted by surface.

### Drive

1. Refuses when a game is running (`rigbusy`: AC Rally itself, or EVO/AC/ACC) or a game
   is already sending telemetry.
2. Starts the game the way EVO's launcher does:
   `systemd-run --user --collect --quiet --setenv=… steam -applaunch 3917090` (on
   Windows `steam.exe -applaunch 3917090`). With `LAPTRACE_RALLY_ROOT` set (a test copy of
   the game folder) it never starts the game.
3. **No pre-select.** AC Rally had never been started on the game PC: its Proton prefix
   (`compatdata/3917090`) holds no save or config, and the event setup lives in the save
   game rather than a text file. So nothing is written; the page and the reply say which
   stage and car to pick in the game's menu ("pick Single Stage, Sweden · Värgåsen, Cut 1,
   forward, and the Audi Quattro").
4. **For this stage** (ticked before Drive): *Co-driver reads pace notes* turns on the
   co-driver (`/api/codriver/settings`); the line under it says how many notes the
   stage has (pace notes are per recorded stage name, so this needs a finished run of
   it, picked from Continue or matched by name). *Shakers on* sets the shakers' enabled
   switch (`/api/shaker/config`). Only what differs from now is changed, after the game
   was asked to start.
5. The strip under DRIVE goes Launched → Connected (rally telemetry) → On stage.

### Continue

Stage + car pairs laptrace recorded (game `rally`, the player's timed runs), newest
first, with runs and best time. Recorded names are matched to the catalogue where they
agree: a named stage variant or a location's place in the name ("Sisteron",
"Värgåsen"→"vargasen", accents ignored), a car whose name holds the recorded one or the
other way round. Cut and full variants cannot be told apart from the recorded name, so
those match only the location ("driven here" on its cards). The static page's exact
stage and car strings have not been seen live yet.

### To check on the first live drive

1. DRIVE starts AC Rally through Steam (and nothing else), with the bridge if its launch
   options are set (above).
2. The menu names in the hint ("Single Stage", rally, stage, variant) are what the game
   shows; correct `LOCATIONS` / `CARS` in `rallylaunch.rs` where they differ.
3. The recorded stage and car names (static page) match the catalogue: after one run,
   Continue's tile should show the stage card as driven and the car with its runs.
4. Whether AC Rally writes a save or config file that could carry the stage and car (in
   `compatdata/3917090/pfx/drive_c/users/steamuser/AppData/Local/acr/Saved/`). If it is a
   readable text file, pre-select can be added the evolaunch way (backup, byte-exact
   round-trip).

## Temperatures: kelvin (lap 108)

The physics page is ACC's layout, but temperatures are in **kelvin**, not °C.

| Lap 108 (`tyres` column) | stored | as K → °C |
|---|---|---|
| tyre core, end (4 wheels) | 315.2–316.6 | 42.1–43.5 |
| tyre core, max | 315.2–316.7 | 42.1–43.5 |
| brake, max | 400.3–403.2 | 127.1–130.1 |
| pressure, end | 30.4–30.5 | psi already: left as it is |

In acr.exe's physics writer (VA 0x1462a6600; page at rbp+0xa0) tyreCoreTemperature
@152 and tyreTemp @696 are the same sim double converted to float, and brakeTemp
@348 is the sim's float copied as it is: no 273.15 is subtracted. wheelsPressure
@88 is also a straight copy. The run's samples hold no temperatures and its tyre
summary starts at 0 (nothing written yet on the first frame), so there is no cold
reading near 293 K to show; the evidence is the values above and the straight copy.

`rallytemps.rs` converts live pages and, on server start, stored runs (a run is
still in kelvin when its tyre core is above 200). airTemp @288, roadTemp @292 and
waterTemp @712 are also written without a visible conversion; laptrace does not
read them for rally.

To check on the next drive: tyre and brake temperatures on the pit wall during a
stage look like °C (tyres near ambient at the start, warming from there).

## Map and damage fix (after the first real drive, 2026-12-04)

The first real run: Greece Loutraki - Aghii Theodori in the Hyundai i20N Rally2 (lap 108,
9:29.967, stage 10 773.6 m, 37 155 samples). The map and the damage card did not work.

**Map.** #182 read carCoordinates as Unreal (cm, Z up), multiplied them by 0.01 and
rotated the axes. Lap 108 shows they are already AC's (x, y up, z) in metres:

| Lap 108 samples | as #182 stored them | read as AC's frame |
|---|---|---|
| plan-view path | 93 m | 10 637 m (97% of the stage driven: 10 472 m) |
| plan-view box | 7 × 54 m | 5.4 × 4.8 km |
| height | stored on the map's x axis | 454 m range, a steady climb |
| steering vs bends (share that agree, AC = +0.9…+1.0) | — | +0.77 (gravel slides lower it) |

So every rally map drew a 100× too small, side-on line, and the pace-note radii were
100× too tight. Fix: `rally::COORD_SCALE = 1` with no axis swap; `rallymap.rs`
rewrites runs stored before the fix ((x, y, z) ← (z, x, y) × 100, wheel-event x/z
too) on server start, only those whose plan view is under 1/20 of the stage length,
so it runs once in effect. The game writes (0, 0, 0) before the car is placed (lap
108's first sample): the server now keeps the last real position, and the live maps
skip (0, 0). A stage is not a loop: the pit wall and dash maps mark the start (green
S) and the finish (chequered). `examples/replay_rally.rs` replays a stored run as
live rally pages for checking.

**Damage.** The pit wall's damage card reads physics carDamage[5] (@224–243). In
acr.exe's physics writer (VA 0x1462a6600) the page is built at rbp+0xa0 (packetId
at +0, gas +4 … speedKmh +28 match), and carDamage is rbp+0x180–0x193: the only
stores there are the zeroing `movaps [rbp+0x180], xmm0` (xmm0 = 0) and
`mov [rbp+0x190], eax` right after `xor eax, eax`. **AC Rally does not publish
damage**, so the card said "OK" whatever happened. It now says "Not published by AC
Rally" for rally. The engineer's damage calls cannot fire on rally for the same
reason.

Still to check live: that the map's left/right is the right way round on screen
(the steering test says it matches AC's convention, but a mirrored stage would pass
it too if the steering sign were mirrored as well), and the new start/finish marks.
