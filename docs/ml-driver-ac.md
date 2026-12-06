# RL driver in Assetto Corsa

> Experimental, behind the **real-driver** feature, like everything in
> [ml-driver-live.md](ml-driver-live.md). Never online. **Driven in the game
> once** (2026-12-06, #357, below): the Hotlap launch onto the line and the
> hand-over to the policy at Lime Rock, MX-5 Cup.

## Why the car never moved, and the fix

The night loop's first real AC runs (2026-12-06 12:49-12:56) sent full
throttle for 40 s while AC reported gas 0, brake 1.0, neutral, 0 km/h. It was
not the pad: GE-Proton 9-20's XInput reads it perfectly (slot 0, both
triggers, the stick), Steam does not hide it (its `SDL_GAMECONTROLLER_IGNORE_DEVICES`
does not list 045e:028e) and Wine's winedevice.exe has it open. Two things
held the car:

1. **AC's start menu.** Every AC session opens on its menu (Drive, Info,
   Setup) with the car held - neutral, brake 1.0, no input read at all, pad,
   wheel or keyboard - until somebody clicks **Drive**. The preset now also
   turns on CSP's **Force start** (`Documents/Assetto Corsa/cfg/extension/gui.ini`
   `[BASIC] FORCE_START=1`), which goes straight to driving. It is backed up
   and put back with the controls (a gui.ini that did not exist is removed
   again; one whose Force start you turned on yourself is left alone).
2. **Gears.** AC's automatic gearbox is Content Manager's assist, written
   into `assists.ini` from CM's own Assists settings at every launch (yours:
   automatic gearbox off), and the policy has no gears. drive.py now shifts
   through the pad (`ml/laptrace_ml/gears.py`, `drive live --gears auto`):
   neutral -> first when it asks for throttle, up near the limiter, down
   below half the revs, with AC's own X360 buttons (A up, X down; the preset
   writes `[GEARUP]`/`[GEARDN]` `XBOXBUTTON`). With AC's automatic gearbox on
   it leaves the gears to AC.

And if AC still reads nothing: drive.py stops after 5 s of throttle with the
car standing and AC reading no throttle ("AC is not reading the laptrace
virtual pad", respond.py `Standstill`, AC only), the page shows it in red, and
the night loop ends the night at once instead of restarting AC.

**The run that moved** (run log `20261206T182343-acpad-drive.jsonl`
on the game PC): RL preset + Force start, the pad daemon from this branch,
AC started through Steam and CM into the Hotlap, `drive live --arm
--pit-start --max-s 90` with the 2026-12-03-sim2real Lime Rock model, armed
from the page's API. Neutral -> first by the pad's A, 0 -> 53 km/h, Launch ->
Handing over -> RL, then off track after 9 s of the policy (0.8 m past the
left edge, still in first: the upshift rule wanted 0.5 throttle, the policy
held 0.4 at the limiter; now 0.15). AC's own fit of that run: steering gain
0.998, throttle 0.999, 35 ms lag: AC's X360 input with the preset is 1:1.

What AC adds to the RL driver: the pad bound by a controls preset instead of
by hand, a start on the track instead of the pits, the one-button demo for AC
combos, AC's own off-track signals, and a look at driving through CSP Lua
instead of a pad.

Models: Lime Rock (no chicane) and Road America, MX-5 Cup
(`ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup`,
`ac-lilski_road_america-default-ks_mazda_mx5_cup`).

## 1. Controls: the `laptrace RL` preset

**RL driver → Setup → AC controls.** With AC and Content Manager closed:

- **Use laptrace RL controls** saves your `Documents/Assetto Corsa/cfg/controls.ini`
  (beside the database, `acrl-backups/<time>/cfg/controls.ini`), saves the
  preset where CM lists your presets (`cfg/controllers/savedsetups/laptrace RL.ini`)
  and writes it into `controls.ini`, which AC reads when it starts.
- **Back to my controls** puts the saved file back, byte for byte. It refuses
  if `controls.ini` no longer holds the preset (you loaded another one in CM
  since), so it never undoes a change of yours.
- Nothing happens without the click, and both refuse while AC or CM runs.
  A second Use takes no new backup: the newest is always your own controls
  (also when it only adds a key a newer preset has, such as the restart button).

The pad is an Xbox 360 controller, so the preset uses **AC's own gamepad
input (X360)**: left stick X steers, RT is throttle, LT brake, nothing to
bind. Only these keys change; every other line (your wheel's bindings,
keyboard, CSP's keys, comments) stays as it was:

| key | value | why |
|---|---|---|
| `[HEADER] INPUT_METHOD` | `X360` | the pad, not the wheel |
| `[X360] JOYPAD_INDEX` | `0` | the pad is the only XInput controller (the Moza is not one) |
| `[X360] STEER_THUMB` | `LEFT` | the pad steers with the left stick |
| `[X360] STEER_GAMMA` | `1` | linear (yours: 3.01) |
| `[X360] STEER_FILTER` | `0` | no smoothing (0.6) |
| `[X360] SPEED_SENSITIVITY` | `0` | no steering reduction with speed (0.5) |
| `[X360] STEER_DEADZONE` | `0` | (0.05) |
| `[X360] STEER_SPEED` | `1` | AC's steering follows the stick as fast as it can (0.2) |
| `[X360] RUMBLE_INTENSITY` | `0` | |
| `[GEARUP] XBOXBUTTON` / `[GEARDN] XBOXBUTTON` | `A` / `X` | drive.py shifts (AC's defaults, written explicitly) |
| `[__CM_RESET_SESSION] XBOXBUTTON` | `RTHUMB_PRESS` | the night loop restarts the session through the pad (right stick click, free in AC's X360 defaults): CSP's "Restart session" hotkey (`extension/config/data_controls_props.ini`, handled by CSP per `data_hotkeys_supported.txt`; XInput names from CSP's `dwrite.dll`) |
| CSP `gui.ini` `[BASIC] FORCE_START` | `1` | no start menu: AC drives off at once (else it holds the car until you click Drive) |

Why not Wheel mode with the pad's axes (the old CM steps): DirectInput shows
an Xbox 360 pad's two triggers on one shared axis, so throttle and brake
cannot be bound separately there; X360 mode reads them apart. What AC's X360
steering does between the stick and the wheels (`STEER_SPEED` = 1 is not
necessarily instant) is exactly what **Calibrate** measures: run it once on the
preset and the driver corrects for the lag and gain it finds.

While the preset is loaded your wheel does nothing in AC; the driver still
reads it (evdev) to hand back control when you touch it.

`GET /api/acrl` (status), `POST /api/acrl/controls/apply`,
`POST /api/acrl/controls/restore` (crates/server/src/acrl.rs).

## 2. Start on the track: a Hotlap

The policy only takes over a moving car on its racing line. From AC's pit box
it would need a pit-exit path (pitout.py), which only exists where you drove
one. A **Hotlap** session puts the car on the track instead, at the track's
`AC_HOTLAP_START_0`, standing, facing along the track. At Lime Rock that spot
is **1.1 m from the policy's racing line, 710 m before the start line**
(read from the track's `actiming.kn5`; the same for both layouts).

race.ini is written as the launcher writes a practice (aclaunch.rs, CM's
writer), alone, then the session becomes a Hotlap as CM's own
`HotlapProperties` writes it:

```ini
[SESSION_0]
NAME=Hotlap
TYPE=4
DURATION_MINUTES=0
SPAWN_SET=HOTLAP_START
```

with `[RACE] CARS=1`, no AI cars, ghost car off. The previous race.ini is
backed up with the launcher's own backups, so the launcher's **Restore
race.ini** brings it back. On a copy of the game PC's real race.ini (last
used for a Lime Rock practice) the change is only those three
`SESSION_0` keys. AC is then started exactly as the launcher does: Steam →
CM's `acmanager://race/config` URI → `acs.exe`.

**The launch** (ml/laptrace_ml/ac_start.py). With `--pit-start` on an AC
combo, drive.py uses the pit exit when the car is in the pits and a pit-exit
path exists, and otherwise this launch:

1. **Waiting** until the car is standing (or slower than 40 km/h) within 3 m
   of the racing line, all four wheels on the track (AC's `numberOfTyresOut`
   = 0), between fast_lane.ai's edges, no car within 20 m ahead, hands off.
2. **Launch**: a path from where the car stands, joined onto the racing line
   30 m on (the same curve pitout.py uses), then 400 m along it. Speed rises at
   3 m/s² up to 70 km/h, capped by the line's curvature (4 m/s² sideways) and
   braking at 3 m/s² for what is ahead. pitout.py's follower drives it (pure
   pursuit, speed PI, the gentle gas). It stops on 2 m off the path, 15 km/h
   over the path's speed, a car ahead, three wheels off the track, a spin,
   stale telemetry, and every stop of drive.py.
3. **Handing over** at 40 km/h on the line, blended in over 1 s, then the
   policy alone (pitout.py's hand-over, unchanged).

The page shows Launch · Handing over · RL. Already rolling on the line at
40 km/h, it goes straight to RL.

Tested on a simulated car (`ml/tests/test_ac_start.py`, 14 tests): a ring
track; from the real Lime Rock Hotlap spot on the real Lime Rock line, with
the model's car fit (steering gain, understeer, 0.3 s lag), it hands over after
4.4 s at 40 km/h, 0.33 m off the line, the steering never jumping more than
0.002 in a frame, and the launch stays within 0.5 m of its path. A wrong
steering gain (×0.7, ×1.4), a crooked start (2 m off, 9 degrees), touching the
wheel, and every refusal are covered.

## 3. The demo lap for AC

The Drive tab's **Watch the RL driver lap** now works for AC combos
(rldemo.rs):

1. **Start AC: Hotlap, alone** — refused unless the laptrace RL controls are
   in use, the pad is on, nothing is running and the combo is in AC's
   content. Writes the Hotlap race.ini and starts AC through CM. Waits up to
   3 min for laptrace to see the car (AC loads slower than EVO).
2. **Launch and drive, N laps** — Arm with the start above.
3. **Stop**, then **Replay vs your best**, as for EVO.

Already live on the track, it skips the launch and arms at once. Live in the
pits, it needs a pit-exit path (as before). AC needs no auto-start (that is
EVO's). A test server with `LAPTRACE_RLDEMO_FAKE=1` and an `ac-` model runs a
scripted AC demo for screenshots.

## 4. Off track and start checks

AC's own signals, already in the telemetry: `tyres_out` (AC's
`numberOfTyresOut`) and the track edges from fast_lane.ai (`/api/track-edges`,
the policy's `<combo>.edges.json`). The policy's check is unchanged (0.75 m
past an edge, or four wheels out). The launch adds: start only with all four
wheels on and inside the edges; stop at three wheels out.

## 5. CSP Lua: driving without a pad (investigation only)

Read from the Lua SDK on the game PC (`assettocorsa/extension/internal/lua-sdk`,
CSP 0.3.1 build 4302). Nothing was written into the game folder and nothing
was run.

**There is a direct API.** `ac.overrideCarControls(carIndex)` (in `ac_apps`,
`ac_new_modes` and `ac_tools`):

> Overwrite car controls entirely. Easier than simulating inputs with fake
> gamepads and keypresses. carIndex: 0-based car index (only controls for AIs
> and user cars can be overriden). Returns `ac.CarControlsInput?`

`ac.CarControlsInput` fields: `steer` (-1..1, `math.huge` = leave the user's),
`gas`, `brake`, `handbrake` (0..1, the final value is the **maximum** of the
user's and this), `clutch` (the minimum), `combineAxis` (0.3.0-preview125+:
`false` = override the pedals entirely instead of taking the maximum),
`requestedGearIndex`, `gearUp`/`gearDown`, and `:active()` (read by AC physics
in the last couple of frames). Also seen: `physics.getCarInputControls()`
(the user's real input even while overridden), `physics.lockUserControlsFor(t)`,
`physics.setCarAutopilot(active)` (AC's own AI drives the player's car),
`ac.readMemoryMappedFile(name, layout)` / `ac.writeMemoryMappedFile`.

**How it would work.** The laptrace CSP app (csp-app/laptrace, an `ac_apps`
script, already publishing `Local\laptrace_cars` with
`ac.writeMemoryMappedFile`) would open a second shared memory
(`ac.readMemoryMappedFile('laptrace_drive', …)`): a sequence number, steer,
gas, brake, an armed flag. laptrace-bridge.exe, which already runs in AC's Wine
session and maps AC's pages, would write it from what drive.py sends today to
the pad (UDP). Each frame the app would set `ctl.steer/gas/brake` from it with
`combineAxis = false`, and stop overriding (leave `steer = math.huge`) when
the sequence stops moving for 200 ms, the flag drops, or
`physics.getCarInputControls()` shows the real wheel moving.

**What it would gain:** no virtual pad, no controls preset, no binding, no
"game only sees controllers present at launch", no Steam Input. The wheel
stays bound, so taking over needs no preset switch; the override can read
the user's real input to hand back instantly. Exact values, no stick
processing in between (X360's steer speed), so the calibration would be
nearly 1:1.

**Unknowns, to check before building it:** whether `overrideCarControls`
works from an **app** script offline (the SDK lists it for apps; some
physics-touching calls are allowed only in certain script types or offline
— its doc says nothing about that); its lag (it is applied at the next
physics step); and the extra Wine shared-memory hop (the bridge already does
this for AC's pages, so it is expected to work). It is AC-only: EVO has no CSP.
It is **not built**: the pad works for both games and is what was asked;
this is the alternative if the pad is a nuisance in AC.

## Live check (on the game PC)

Once, with AC closed:

1. Server built with `--features real-driver`; pad on before AC.
2. RL driver → Setup → **AC controls → Use laptrace RL controls**. Check the
   card says AC will load the laptrace RL controls; CM's controls page should
   show input method Gamepad and the preset `laptrace RL` in its list.
3. Start AC (practice, alone, Lime Rock no chicane, MX-5 Cup), **Calibrate**
   in the pits (Setup tab) and **Use this calibration**: this measures what
   AC's X360 steering does with the pad. Close AC.

The demo:

4. Pick the Lime Rock model, press **Watch the RL driver lap**. Check: AC
   starts by itself in a **Hotlap**, the car standing on the track about
   710 m before the start line (not in the pits); the card goes to Launch and drive.
5. Click into AC within 5 s. Watch the launch: Launch → Handing over → RL on
   the Drive tab, the car rolling onto the line, hand-over around 40 km/h.
   Touch the wheel at any point to take it back (it brakes, then releases).
6. After the lap(s), the replay opens.
7. **Back to my controls**, with AC closed. Check CM shows your wheel again.

What to report if it goes wrong: the run log (Runs tab) of the drive, and
whether the car moved at all (the pad not reaching AC: the red alert on the
Drive tab), steered the wrong way (X360 steering direction), or the Hotlap put
the car somewhere else.
