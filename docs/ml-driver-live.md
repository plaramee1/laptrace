# RL driver in the real game (phase 2)

> **Experimental, off by default, not supported.** Letting the RL driver
> drive the car in the game is a research feature kept for development. It is
> not part of laptrace's supported features. Never use it online.
>
> Turning it on: build the server with `--features real-driver` (with
> deploy/deploy.sh: `LAPTRACE_FEATURES=real-driver` in `deploy/deploy.env`).
> Without it the RL driver page shows only Learning and Runs, the driving
> routes answer 404, the pad is not started, and `drive.py` refuses to make a
> pad unless `LAPTRACE_REAL_DRIVER=1` (the server sets it for the processes it
> starts). `LAPTRACE_REAL_DRIVER=off` in the server's environment turns a
> built-in feature off without rebuilding.

`ml/laptrace_ml/drive.py` lets a policy trained in the lap simulator (phase 3,
`ml/run_rl.sh`) drive the car in AC or EVO, so you can watch it lap. It reads
the server's live telemetry (`/ws/live`, read only), works out where the car is
on the policy's reference line, and writes steer, throttle and brake to a
virtual gamepad called **laptrace RL driver**. The game has to have that
gamepad bound as its steering, throttle and brake. Everything is run from the
**RL driver** page; a terminal is only an alternative (appendix).

**Not tried in a game yet.** Everything below was built and tested with a
recorded lap played back as live telemetry and a fake gamepad. Expect the real
car to be rougher than the simulator: the policy learnt a point mass with
the car's grip, not the full car (no weight transfer, gears, kerbs or tyre
temperature), and the Lime Rock MX5's steering was the weakest part of that
model. Start slow, on a track and car with a model, in practice, alone.

## The page does everything

Open **System → RL driver** (`http://localhost:8420/#/ml-driver`). The server runs
`drive.py` itself (`crates/server/src/mlproc.rs`) and shows each process's
output on the page; no terminal is needed.

1. **Virtual pad.** `Virtual pad: on/off` starts or stops the gamepad daemon
   (`drive pad`); the server restarts it if it dies while on, and the status
   says whether the input device exists. **Turn it on before starting the
   game: games only see controllers present at launch.** `Start the pad with
   laptrace` (on by default) starts it with the server, so it is there before
   any game.
2. **Bind (once).** The Steering / Throttle / Brakes buttons sweep that one
   axis through the pad for a minute (`drive bind --axis …`); Stop ends it.
   The page lists the EVO steps (GAMEPAD tab, below).
3. **Model.** Every `<combo>.rl.pt` under `~/laptrace-ml/models`, newest
   first, labelled by its folder (the training date) and combo. The default is
   the newest for the combo the game is on.
4. **Preview (no control).** Runs `drive live` without `--arm` and shows its
   lines: metres along the line, offset, and its steer/gas/brake next to yours.
   Nothing is sent to the game.
5. **Arm RL driver.** Starts `drive live --arm` with the model and session
   length and arms the switch (5 s countdown to click into the game). It then
   **waits**, up to the session length, showing `Waiting: <why>`, until it may
   take over: out of the pit lane, on the racing line (within 3 m), at 40 km/h
   or more, telemetry live, and your hands off the wheel and pedals. Then it
   drives for the session length. So: Arm, switch EVO to the `laptrace RL`
   controls preset, roll onto the line, let go, and it engages by itself.
   With **Start from the pits** ticked (the default when the car is in the
   pit lane) it also starts from the pit box: see
   [Start from the pits](#start-from-the-pits).
   **Stop** turns the switch off; the driver releases (below) and the server
   ends the process. The last stop reason stays on the page.

The server finds Python and the code with `LAPTRACE_ML_PYTHON` (default
`~/laptrace-ml/venv/bin/python`), `LAPTRACE_ML_DIR` (default the
`ml/` of the repo the server binary was built in, else `~/laptrace/ml`)
and `LAPTRACE_ML_MODELS` (default `~/laptrace-ml/models`); the paths are
printed at the bottom of the page. Only the real server (port 8420) starts the
pad by itself; `LAPTRACE_ML_PAD=on|off` overrides that.

## Tabs and the setup checklist

The page has four tabs, each with its own link: **Setup**
(`#/ml-driver/setup`: checklist, pad, bind, calibration), **Drive**
(`#/ml-driver/drive`: model, preview, pit start, arm), **Runs**
(`#/ml-driver/runs`) and **Learning** (`#/ml-driver/learning`). The Setup tab
shows how many steps are still open; the Drive tab names them above the model.

The checklist (`GET /api/mldrive/setup`, `crates/server/src/mlsetup.rs`)
checks each step live, every second:

| step | how it is checked |
|---|---|
| Virtual pad on, before the game | the pad's input device exists, and its `/dev/input/eventN` node was made before the game process (`AssettoCorsaEVO.exe`, `acs.exe`) started (`/proc/<pid>/stat`) |
| Game has the pad open | a `winedevice.exe` process has the pad's event or js node open (`/proc/<pid>/fd`); other holders (Steam) are named |
| Pad bound in the game | **Check** sweeps the steering through the pad for 6 s (`drive bind --axis steer`) and samples the game's reported steer: it must follow the sweep (correlation 0.6 or more, over any lag up to one cycle). Only with the car stationary in the pits; otherwise "not checked". A calibration for the car with a steering axis also counts. |
| Calibrated for this car | a stored calibration for the live game + car |
| Automatic gearbox on | EVO: the Automatic gearbox assist in EVO's own assist save, when the Custom preset is in use; AC: `autoShifterOn` from the game. Otherwise the page asks ("It is on", remembered in the browser). |
| Car in the pits or on the line | in the pits (`is_in_pit`, or the player's `in_pitlane`), or the running driver reports it within 3 m of the line |

Each open step shows how to fix it, and a button where the page can do it
(turn the pad on, Check, jump to the Bind or Calibration card). On a test
server `LAPTRACE_PROC` and `LAPTRACE_DEV_INPUT` point the probes at a fake
`/proc` and `/dev/input`.

## Start from the pits

The policy only learnt to drive a moving car on the racing line, so on its
own it can only take over there. `ml/laptrace_ml/pitout.py` gets it there
from the pit box, the way you do it.

**The path.** `pitout.py extract` reads a copy of the database, takes your laps
that leave the pits (EVO laps marked `pit`, AC out laps), joins laps that run
on into each other, and cuts out each **departure**: from the last standstill
off the racing line until the car has been on the line at 40 km/h and within
1 m of it (or stops, jumps back to the pits, or the recording ends; a final
braking to a halt is cut off). The departures are averaged into one path with
a speed profile: the longest is the base, others extend it, each is projected
onto it and the mean offset and speed per metre become the path. Where none
of your departures reaches the racing line, a smooth curve joins the last
driven metre onto the line 80 m further on, at 1.5 m/s² up to 60 km/h. That
part was **never driven**: the page draws it dashed in orange. Steering gain:
from the model's own car fit (`<combo>.rl.json`, the same one the simulator
uses), else fitted from your low-speed laps.

```sh
cd ~/laptrace/ml
~/laptrace-ml/venv/bin/python -m laptrace_ml.pitout extract --db <copy of laptrace.db> \
  --data ~/laptrace-ml/models/2026-12-02/work/data --server http://localhost:8420 \
  --out ~/laptrace-ml/models/$(date +%F)-pitout
# replay your departures and drive a simulated car along the path into the policy:
~/laptrace-ml/venv/bin/python -m laptrace_ml.pitout check <out>/<combo>.pitout.json --db <copy> --data <data> --model <combo>.rl.pt
```

On 2026-12-02 (`~/laptrace-ml/models/2026-12-02-pitout/`):

| combo | your departures | driven | joined (never driven) | RL from |
|---|---|---|---|---|
| Kyalami 296 GT3 (EVO) | 5: laps 47, 49, 50, 79 (box to the line, 0-45 km/h) and 77-78 (box down the pit lane to where you stopped, 4 m off the line) | 158 m | 139 m | 210 m |
| Lime Rock MX5 (AC) | 1: lap 14 | 316 m | – | 301 m |
| Laguna Seca MX5 (EVO) | 1: lap 64 | 163 m | 132 m | 226 m |
| Bathurst 911 Cup (EVO) | 1: lap 71 | 193 m | – | 171 m |

Kyalami's five departures agree within 0.36 m. None of them reaches the
racing line, so the join there is the part to watch. Driving one clean pit
exit onto the line and running `extract` again replaces it with yours.

**Driving it.** `drive live --arm --pit-start` (the page's Arm with Start from
the pits). Once armed it waits until the car is on the path (within 2 m) and
before the hand-over point, slower than the pit limit, no car within 20 m
ahead, hands off. Then:

1. **Pit exit**: pure pursuit on the path (look-ahead 4-15 m with speed) and a
   speed PI to your speed there, under the pit limit minus 3 km/h in the pit
   lane (60 km/h unless the file says otherwise) and a gentle launch: gas from
   0.2 rising at most 0.6/s, target speed rising at 2.5 m/s² from where it
   started.
2. **Handing over**: once the car is out of the pit lane, past the path's
   hand-over point, at 40 km/h or more, within 3 m of the racing line and
   heading along it, the policy starts and its steer, gas and brake are
   blended in over 1 s.
3. **RL**: the policy alone, with every check of the table below.

The page shows the phase (Pit exit · Handing over · RL) and each run log
frame has it (`ph`). If the car is already on the line at 40 km/h it skips
straight to RL. EVO: the **automatic gearbox** must be on (the policy and the
follower have no gears), and EVO's `is_in_pit` stays 0, so the pit lane comes
from the player's `cars[].in_pitlane`.

While leaving the pits it stops (throttle off, full brake 1 s, release) on
everything in the table below that applies off the racing line (switch,
focus, touch, stale telemetry, spin, crash, time, Stop) plus:

| trigger | how |
|---|---|
| Off the pit path | more than 2 m from it |
| Too fast | 15 km/h over your speed at that point of the path |
| Car ahead | any other car within 20 m in front or alongside (`/api/live` cars) |
| End of the path | the path ran out before the hand-over |

**Tested without the game** (`ml/tests/test_pitout.py`, 31 tests, plus the
real ones with `LAPTRACE_DRIVE_DB`/`LAPTRACE_DRIVE_MODELS`): path averaging,
chaining and the join; a simulated car (kinematic bicycle answering the pad,
steering like the model's car fit, ±20-40 % steering-gain error, position
noise) driven from the box: it stays within 0.1 m of the path (Kyalami
0.07 m, Lime Rock 0.04 m) and hands over at 53 km/h (Kyalami) and 69 km/h
(Lime Rock) with steering steps of at most 0.03 per frame; the real policy
then drives the simulated car for 8-18 s (a kinematic car, not the game's:
it is not expected to lap it); your Lime Rock out lap replayed as live
telemetry goes pit exit -> handing over -> RL; every stop trigger above.
Not tried in a game yet.

## Demo lap: one button

The **Demo lap** card on the Drive tab chains the parts above for the picked
model (server `crates/server/src/rldemo.rs`, page `web/src/rldemo.ts`):

1. **Start EVO, to the pits**: Launch EVO with the launcher's current pick, and
   auto-start (`evoauto.rs`) presses Drive, Start and the pit-lane key. Skipped
   when the combo is already live with the car in the pits (any game: that is
   how an AC combo runs). If EVO starts another combo the demo stops there.
2. **Drive out, N laps** (1-3): Arm with Start from the pits, the longest
   session (600 s). It counts the RL laps recorded (`rl-real`, mlreal.rs) after
   the out-lap.
3. **Stop**: the switch off once N laps are in, and the driver process gone.
4. **Replay vs your best**: the compare page opens, your best (A) against the
   newest RL lap (B), playing.

Cancel works in every phase (it stops auto-start's keys or the driver; the game
is never closed). Every stop of the switch and of drive.py still applies: when
one ends the drive early, the replay of what it drove is still offered.
The button is refused, with the reason under it, when the combo has no model
or no pit-exit path, you have no lap of it, the pad is off, the driver is
already running, another combo is live, the car is on track instead of in the
pits, a game is running outside a session, the combo is not EVO and not live,
or EVO auto-start is off. AC combos start AC themselves in a Hotlap instead of
the pits: see [ml-driver-ac.md](ml-driver-ac.md). HTTP: `GET /api/rldemo?model=<path>`,
`POST /api/rldemo/start {model, laps}`, `POST /api/rldemo/cancel`.
A test server (not port 8420) started with `LAPTRACE_RLDEMO_FAKE=1` runs a
scripted fake of the whole demo (about 40 s) for screenshots.

## Night training

Unattended episodes at night, learning between them: see
[ml-driver-night.md](ml-driver-night.md).

## Runs and calibration

**Runs.** Every Preview, drive and calibration started from the page writes a
log, one JSON line per frame, to `~/.local/share/laptrace/mldrive-runs/`
(beside the database; the newest 50 are kept): station and offset on the line,
the edges' widths there, x/z, speed, what the policy asked for, what went to
the pad, what the game reports, whether it was driving, and the stop reason.
The **Runs** card lists them; click one for its charts: offset against the
edges along the line, speed against the combo's phase-3 ghost lap at the same
place (the fastest imported `ghost` lap, not an RL lap from the game), and
commanded vs game steer, throttle and brake over time.

**Calibration.** The policy assumes the game reads the pad one to one. Each
run that drove the pad ends with a fit of what the game actually did, per axis
(`ml/laptrace_ml/calib.py`): **lag** (cross-correlation), **gain** and **dead
zone** (a line through the part that responds), and the **curve** (pad value ->
game value, monotone; steering left/right symmetric). An axis is only usable
when the run moved at least half of it, the game moved, and the curve fits
within 0.12.

- **Calibrate** (card 5): pad on and bound, practice session, car **stopped in
  the pit lane**. Press it, click into the game within 5 s. With the brake held
  it sweeps steering slowly (two cycles, then steps), then throttle (brake
  still held), then the brake alone: about a minute. The server refuses unless
  the game is live with the car stationary in the pits; `drive calibrate`
  checks again and stops (throttle off, brake held 1 s, then rest) the moment
  the car moves more than 2 km/h, leaves the pits, telemetry stops, or the wheel
  is touched.
- **Use this calibration** on a run stores its good axes for that game + car
  (settings table, `GET|POST|DELETE /api/mldrive/calib`). **Forget** removes it.
- `drive live --arm` fetches the calibration for the car the game is on and
  applies the inverse before the pad: for the game value the policy wants, the
  pad value that produces it. Lag up to 100 ms is left alone (sim2 trained
  with 0-100 ms); beyond that it leads the command by the excess (at most
  200 ms). `--no-calib` ignores it. `--steer-scale` only applies when the car
  has no calibration.
- The card shows the calibration in use for the live car, and the running
  driver reports the one it applies.

Refit a log by hand: `python -m laptrace_ml.calib <run.jsonl>`.

## What stops it

It only drives when **both** are true: it was started with `--arm` (the
page's Arm does that), and the switch on the page is armed. It stops on the
first of:

| trigger | how |
|---|---|
| You touch the wheel or pedals, once it drives | any button, or any axis of a `/dev/input/by-id/*-event-joystick` moved more than 4 % of its range (`--touch-pct`). While it is still waiting, touching only delays the take-over. |
| Telemetry stale | a snapshot older than 200 ms, or none for 200 ms; the game paused or in a replay |
| Off track | car centre more than 0.75 m past an edge (as in training), four wheels out, or 25 m from the line |
| Spin / crash | heading more than 1 rad off the line, yaw rate above 2.5 rad/s, speed changing faster than 60 m/s² between frames, or 15 % faster than any lap it learnt from |
| Game not focused | the server asks KWin twice a second while armed; any other window = stop (unknown for 1.5 s also stops) |
| Stop | the page's Stop button |
| Time | the session length (1–10 min, default 2): first as the wait for the car to be ready, then again for the drive |
| SIGTERM / Ctrl-C | the server's Stop, or a terminal |
| Server silent | no answer from the switch for 1 s |
| The pad not reaching the game | steer asked at 0.3 or more (same side) for 0.4 s while the game's own steer reading does not follow (less than a quarter of it, in that direction); the same for throttle and brake. Only judged with the car rolling (2 km/h or more) and the game not holding the brake itself: EVO's pit box ignores every input. The page shows it in red and says it. `python -m laptrace_ml.respond <run.jsonl>` replays a run log through it |
| AC not reading the pad | AC only: throttle asked at 0.3 or more for 5 s while the car stands (under 2 km/h) and AC reads almost no throttle - AC's start menu, or a preset not applied. Says "AC is not reading the laptrace virtual pad"; the night loop ends the night on it |
| Steering check | armed with the car stopped (a pit start): steer +0.5, then −0.5, half brake held, no throttle; the game's steer must follow both ways. When the game's brake does not read the half brake either (EVO's pit box), the check is skipped and the live watchdog covers it. `--no-wiggle` skips it; Calibrate runs it first |

Stopping always does the same thing: **throttle off, full brake for 1 s, then
every axis released** (steering centred). The pad daemon keeps the gamepad; a
new drive means pressing Arm again.

Because the game's controls point at the virtual gamepad, your wheel does
nothing in the game while that preset is loaded: after a stop the car brakes to
a halt and you switch back to your own controls preset to drive.

## Which model drives

Only a model for the game's combo, exactly (game, track, layout, car: the
`<combo>.rl.pt` name and the combo in its `.rl.json`); anything else is
refused, even when picked by hand. The page's default is **Automatic**: the
newest `<combo>.rl.pt` from a **finished** run, a folder under the models dir
with a `README.md` (or `DONE`), or a policy realtrain.py promoted (`best/` +
`VERSION`). A run still training (`2026-12-02-sim3/`) or `dev/` drives only
when picked by hand. The Drive card shows the model in use
(`ml/laptrace_ml/models.py`).

## Once: install and bind

On the game PC, once (the venv is the ML one):

```sh
cd ~/laptrace/ml
VIRTUAL_ENV=~/laptrace-ml/venv uv pip install -r requirements.txt   # adds evdev, websockets
```

Turn off Steam Input for the game so Steam does not remap the gamepad: Steam →
the game → Properties → Controller → **Disable Steam Input**.

### EVO

The pad presents as an **Xbox 360 controller** (left stick X = steer, RT =
throttle, LT = brake). EVO lists it under CONTROL DEVICES as *XInput
Controller* and binds it on the **GAMEPAD** tab, never the WHEEL tab. EVO only
sees controllers present when it starts: **turn the pad on first, then start
EVO**. (Confirmed working 2026-12-02. An unknown-id joystick was listed as
"unknown" or as an XInput pad with unmapped axes; `SDL_JOYSTICK_WHEEL_DEVICES`
did not help.)

1. Options → Controls → **GAMEPAD** tab.
2. For **Steering**, **Throttle** and **Brakes**, one at a time: press that
   button on the page (the axis keeps moving for a minute), click the binding
   box in EVO, then Stop on the page and go to the next.
3. Steering Assist **off**, Speed Sensitivity **0 %**, Steering Filter **0 %**,
   Vibrations and Rumble 0. Apply, and save as a preset `laptrace RL`
   (Manage Presets).
4. Your Moza must be on: the driver refuses without a readable wheel, and
   touching it is how you take over.

Once bound, run **Calibrate** (below) so the driver knows how EVO answers the
pad.

### AC

Nothing to bind: on the **Setup** tab, **AC controls → Use laptrace RL
controls** writes a `laptrace RL` preset into AC's `controls.ini` (AC's own
X360 gamepad input, its gamepad helpers neutral) after saving yours, with AC
closed. It also turns on CSP's Force start (`gui.ini` `[BASIC] FORCE_START=1`,
no start menu holding the car) and binds A/X to gear up/down, which drive.py
uses to shift (`drive live --gears auto|pad|off`). **Back to my
controls** puts both files back exactly. The Hotlap start, the
AC demo and what was found about CSP Lua: [ml-driver-ac.md](ml-driver-ac.md).

The old way still works: in Content Manager → Settings → Assetto Corsa →
Controls, input method Wheel, bind each axis with the page's Steering /
Throttle / Brakes buttons, gamma 1, no filter, dead zone or speed
sensitivity, and save it as a preset.

## Each time: drive

1. Pad on (it is, with the default setting) **before** the game starts.
2. Start a **practice session alone** on a combo that has a model (phase 3 has
   Lime Rock MX5, Kyalami 296 GT3; Road America has no lap).
3. Optional: **Preview** while you drive a few corners, to see it tracks the car.
4. Pick the session length, press **Arm RL driver**, click into the game within
   the 5 s countdown.
5. Load the `laptrace RL` controls preset (EVO: automatic gearbox on), hands
   off. With **Start from the pits** (car in the pit box or pit lane) it drives
   out along your pit exit and hands over on the racing line; without it, get
   onto the racing line at 40 km/h or more yourself. The page shows what it is
   waiting for and the phase; it takes over by itself. Grab the wheel or press
   Stop to end it.
6. Load your own controls preset again.

## Appendix: from a terminal

Everything the page does is a `drive` subcommand, from `~/laptrace/ml` with
`~/laptrace-ml/venv/bin/python -m laptrace_ml.drive …`. A terminal
driver answers the same switch, so the page's Arm only arms it (it starts its
own driver only when none is heartbeating).

| command | what it does |
|---|---|
| `drive pad` | the gamepad daemon (UDP 127.0.0.1:8429, `[steer, gas, brake]` or `[steer, gas, brake, buttons]`, buttons A=1 B=2 X=4 Y=8); start before the game |
| `drive bind` | interactive: Enter to start/stop each axis in turn |
| `drive bind --axis steer\|throttle\|brake --seconds N` | one axis through the pad, no prompts (the page's buttons) |
| `drive live` | preview: prints what it would do, no gamepad (`--print-hz`) |
| `drive live --arm --max-s S [--wait-s W]` | the real thing; waits up to W s (default S) for the car to be ready, then drives at most S s |
| `drive live --arm --pit-start [--pitout F] [--pit-limit-kmh K]` | also starts from the pit box along the pit-exit path (newest `<combo>.pitout.json` under `--models`) |
| `pitout extract --db <copy> --data <dir> --out <dir>` | your pit exits -> `<combo>.pitout.json` |
| `pitout check <file> --db <copy> [--model M]` | replays your departures and drives a simulated car along the path into the policy |
| `drive device` | creates the gamepad, prints its node, removes it; refuses while a game is live |
| `drive calibrate [--run-log F]` | car stopped in the pits: sweep each axis through the pad and fit the game's response |
| `drive replay --db <copy> --combo <id> --lap best` | a recorded lap played as live telemetry into a fake gamepad; prints how the policy's inputs compare with yours |

Without the pad daemon, `live --arm` creates its own pad, which a running game
will not see.

Server side: `crates/server/src/mldrive.rs` (the switch: `GET /api/mldrive`,
`POST /api/mldrive/arm|stop|heartbeat`) and `crates/server/src/mlproc.rs` (the
processes: `POST /api/mldrive/pad|bind|bind/stop|preview|preview/stop`,
`PUT /api/mldrive/pad/autostart`, `GET /api/mldrive/models`) and
`crates/server/src/mlruns.rs` (run logs and calibration: `GET /api/mldrive/runs[/{id}]`,
`GET|POST|DELETE /api/mldrive/calib`, `POST /api/mldrive/calibrate[/stop]`); `GET /api/mldrive/pitout?combo=`
serves the newest pit-exit path, and Arm takes `pit_start`. Tests:
`ml/tests/test_drive.py`, `ml/tests/test_calib.py` and `ml/tests/test_pitout.py` (`python -m unittest discover -s tests` from `ml/`;
`LAPTRACE_DRIVE_DB` and `LAPTRACE_DRIVE_MODELS` add the real-lap replay);
`ml/tests/fake_drive.py` stands in for `drive` on a test server
(`LAPTRACE_ML_PYTHON=…/fake_drive.py LAPTRACE_INPUT_DEVICES=/tmp/devices`).
