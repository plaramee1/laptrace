# laptrace

Lap analysis, live telemetry and a race engineer for sim racing, running on
your own PC and served as a local website. It records every lap you drive in
**Assetto Corsa**, **Assetto Corsa EVO**, **Assetto Corsa Competizione** and
**Assetto Corsa Rally**, and shows them on any browser in the house: the PC,
a phone on the wheel stand, a tablet as a pit wall.

It runs on **Linux** (the games under Steam's Proton) and on **Windows**. Both
are first-class: the same server, the same pages, the same data.

Nothing leaves your PC. There is no account, no cloud and no telemetry about
you; the only network traffic is between the game, the server and your browser.

![The pit wall during a race: timing tower, track map, engineer controls, tyres, fuel and strategy](docs/images/guide/pitwall.webp)

*The pit wall on a second screen or a tablet, here fed by the built-in fake race.*

**New here?** The [user guide](docs/guide/README.md) explains every page, and
[Getting started](docs/guide/getting-started.md) gets you from download to your
first recorded lap.

## Features

Each area below has its own page in the guide with how to open it, how to use
it, and its limits. In the app the top bar groups the pages as **Drive** (the
launcher), **Dashboards**, **Analyse**, **Achievements**, **Car**, **AI Driver**,
**Mods** and **System**; Ctrl/Cmd-K searches all of them.

### Live telemetry and the pit wall

![Full-screen dashboard: rev lights, gear, speed, live delta, tyres and standings](docs/images/guide/dash.webp)

- **Dashboard.** A full-screen driving display: rev lights, gear, speed, live
  delta to your best lap, sector deltas, tyres, fuel and the standings. Put it on
  any screen next to the wheel.
- **Pit wall.** Everything at once for a second monitor or a tablet: timing
  tower with gaps and sectors, track map with every car, the cars just ahead and
  behind on track, fuel and a pit-stop plan, tyres, brakes, damage and live
  traces. It is also where you switch the race engineer on.
- **Phone view.** A big, glanceable speed/gear/delta screen for a phone on the
  wheel stand; it keeps the phone's screen awake.
- **Stream overlay.** A transparent HUD (gear, speed, rpm, delta, inputs,
  sectors, map) to add to OBS as a browser source; pick what to show and copy
  the URL.
- **Race tools.** Are you gaining or losing on the cars ahead and behind, your
  ideal lap, laps of fuel left and litres to add.
- **Idle screen.** With no game running, the phone, dashboard and pit wall show
  your name and race number.
- **Recording switch.** The **REC** chip on the pit wall stops laps from being
  saved for a session you don't want in your stats.

More: [Live pages](docs/guide/live.md).

### Lap analysis and compare

![Compare page: sector table, time delta chart, speed chart and track map coloured by where lap B gains or loses](docs/images/guide/compare.webp)

- **Every lap, kept.** Speed, pedals, gear, steering and position for every lap,
  in one local file, grouped by car and track, with sector times, personal
  bests and invalid laps marked.
- **Compare any two laps.** Delta, speed, throttle, brake, steering and gear
  charts on one distance axis, a track map coloured by where you gain or lose,
  and a replay of both laps together, also in **3D** with a ghost car.
- **Theoretical best and simulated lap.** Your best sectors stitched together,
  and the fastest lap the car could do within the grip you have actually used —
  so you know how much is left.
- **Corner by corner.** Braking point, minimum speed, line and throttle for each
  corner, drawn on a zoomed map of the real road, plus lock-ups, wheelspin and
  track-limit hits.
- **Tracks and cars.** A page per track with every car's best lap overlaid and
  an incidents heatmap (off-tracks, lock-ups, wheelspin, spins) with your
  problem corners; a page per car with its tracks, ranks, progress, mastery and
  recent sessions.
- **Sessions, progress and stats.** Sessions grouped as you drove them with
  consistency and fuel/tyre use, progress over weeks, mastery levels, race /
  pace / safety ratings, achievements, a weekly challenge and a race log.
- **Share a lap.** Download a lap as one file; a friend imports it and compares
  against it like any other lap. **MoTeC** `.ld` export for i2.

![Car page: one car on every track with its best laps, ranks and progress](docs/images/guide/car.webp)

More: [Laps and analysis](docs/guide/laps-and-analysis.md).

### Coaching and the race engineer voice

![Corner coach: each corner's numbers next to a zoomed drawing of both lines and the ideal line](docs/images/guide/coach.webp)

- **Race engineer.** A spoken engineer on a local voice: lap times, gaps and
  who is closing, the rival ahead, fuel and when to box, flags, purple sectors.
  Three chattiness levels; a spotter for cars alongside.
- **Practice coach.** In practice it picks the corner costing you the most time,
  tells you what to change (brake later, carry more speed, get on the power
  sooner) and tells you when it is sorted.
- **Push-to-talk.** Hold a wheel button and ask "what's the gap", "how much
  fuel", "train turn five" — it answers on the radio.
- **Debriefs and plans.** A spoken and written debrief after each session, "what
  to work on next" on the home page, session goals and a plan to tick off.
- **Tyre pressures.** Hot-pressure readings turned into the cold-pressure change
  to make at the next stop.

More: [Coaching and the race engineer](docs/guide/coaching-and-engineer.md).

### Setups

![Setups page: each setup you drove with its laps and best time, handling hints and the setup assistant](docs/images/guide/setups.webp)

- **Setup history.** Every setup you drove per car and track, with laps, best
  and average, and what changed from the setup before.
- **Handling hints and setup assistant.** Understeer and oversteer read from
  your own laps, corner phase by corner phase, and a suggested change to try.
- **Setup ideas.** Changes to try, worked out by driving a simulated copy of
  the car with each change.
- **Setup diff and car compare.** The setup difference between two laps on the
  compare page; two cars side by side on the same track.

More: [Setups](docs/guide/setups.md).

### RL driver (in a simulator, never in your game)

![RL driver tips on the compare page: where the trained driver is quicker, corner by corner](docs/images/guide/rltips.webp)

- **A driver trained on your laps.** A reinforcement-learning driver learns in a
  lap simulator built from your own laps of a car and track.
- **Ghosts, ideal line and tips.** Its laps show up as ghost laps you can
  compare against, its line is drawn on the maps, and it gives per-corner tips
  ("2 m tighter at the apex").
- **Shadow mode.** While you drive, it works out what it would have done at each
  corner and shows the difference — nothing is sent to the game.
- Letting it drive the car in the game (EVO, and AC through a controls preset)
  is an experimental development feature, left out of normal builds (see
  [Safety notes](#safety-notes)).

More: [RL driver](docs/guide/rl-driver.md).

### Video sync and OBS

![Settings → Video: Set up OBS for me, recording folder, storage limit and auto record](docs/images/guide/settingsvideo.webp)

- **Recordings next to your laps.** OBS recordings are matched to laps, so the
  compare page plays the video of both laps in sync with the charts.
- **Set up OBS for me.** One button configures OBS (WebSocket, recording folder,
  format, a scene) and backs up what it changes; auto record starts and stops
  with the game.
- **Storage limit.** The oldest recordings are deleted when the folder is full;
  the ones you keep stay.

More: [Video and OBS](docs/guide/video-and-obs.md).

### Bass shakers

![Bass shakers page: effects with strength, tone and front/rear balance, per-car profile and the output device](docs/images/guide/shaker.webp)

- **Built-in tactile feedback.** Gear shifts, road bumps, kerbs, wheel slip,
  lock-ups, ABS, traction control, impacts and engine, computed from telemetry
  and played on a sound card driving your shakers.
- **Tune by feel.** Strength, tone and front/rear balance per effect, a test
  button for each, a profile per car. Off until you switch it on.

More: [Shakers](docs/guide/shakers.md).

### Launchers and mods

![Launch page: continue, suggested picks and your ratings for the selected car and track](docs/images/guide/launch.webp)

- **Launch from the browser.** Pick car, track, session, weather and time for
  AC, ACC, AC EVO or AC Rally, then start the game. Practice, hotlap,
  qualifying, race and race weekend where the game allows (some EVO modes need
  one start in the game first; AC Rally is picked in its own menu). Continue
  the last pick; EVO and AC keep favourites and suggest picks.
- **Livery editor.** Paint your own AC skins on the 3D car, or ACC liveries on
  its flat template, and install them without touching the originals
  ([guide](docs/guide/liveries.md)).
- **EVO extras.** Liveries, built-in setup presets, an optional auto-start that
  drives EVO's menus to the track, and an update guard that refuses to write
  saves on a game build it has not checked.
- **EVO mods.** Install, switch on/off and remove car mods and liveries without
  touching the game folder.
- **Ghost in AC.** The laptrace app in Assetto Corsa (CSP) draws your best lap,
  the RL driver's or any lap you pin as a see-through car on track.

More: [Launchers and mods](docs/guide/launchers-and-mods.md).

### Linux and Windows, health and settings

![Health page: each part of laptrace with its state](docs/images/guide/health.webp)

- **Linux and Windows.** The same server, pages and data on both; on Linux the
  games run under Proton and a small bridge forwards their telemetry.
- **Health.** One page and a status dot showing each part (game feed, voice,
  backups, push-to-talk, shakers, disk space) and the fix for any that is off.
- **Backups, notifications and more.** Nightly database backups, an optional
  session summary pushed to your phone (ntfy), a search palette (Ctrl/Cmd-K),
  keyboard shortcuts, a What's new page, and optionally your own game
  screenshots as page backgrounds.

More: [Getting started](docs/guide/getting-started.md) ·
[Settings and system](docs/guide/settings-and-system.md) ·
[Troubleshooting](docs/guide/troubleshooting.md).

## Supported games

| Game | Telemetry | Notes |
|---|---|---|
| Assetto Corsa (with Content Manager + Custom Shaders Patch) | yes | the CSP app in `csp-app/` adds every car's position and the setup |
| Assetto Corsa EVO | yes | launcher, setups, liveries, mods; layouts checked against the game build in [docs/evo-launcher.md](docs/evo-launcher.md) |
| Assetto Corsa Competizione | yes | layout from Kunos's documentation, not yet checked in a live session; on Linux paste the [bridge launch option](docs/guide/launchers-and-mods.md#the-bridge-in-acc-and-ac-rally) |
| Assetto Corsa Rally | yes | stages, splits, pace notes; the game publishes no damage; same launch option step as ACC on Linux — [docs/ac-rally.md](docs/ac-rally.md) |

## How it fits together

```
game (shared memory) ──> laptrace-bridge ──UDP──> laptrace-server ──HTTP/WebSocket :8420──> browser
```

- `crates/bridge` — `laptrace-bridge.exe`, a small Windows program that reads
  the game's shared-memory pages and forwards them over UDP. On Linux it runs
  inside the game's Proton (Wine) session; on Windows it runs beside the game.
- `crates/server` — `laptrace-server`: decodes the pages, records laps, runs the
  engineer and serves the website on port 8420.
- `crates/proto` — the packet format between the two.
- `web/` — the website (TypeScript, Vite, uPlot).
- `csp-app/laptrace` — the in-game Lua app for Assetto Corsa (CSP).
- `deploy/` — install script, systemd units, the voice and pit wall helpers.
- `ml/` — the ML training code: simulator, RL, ghosts (Python, PyTorch).

Every part with its ports and code paths, in diagrams: [docs/architecture.md](docs/architecture.md).

## Install on Linux

You need Rust (stable, via rustup) with the `x86_64-pc-windows-gnu` target and
MinGW-w64 for the bridge, Node.js 20+ for the website, and the games installed
through Steam with Proton.

```sh
git clone https://github.com/plaramee1/laptrace.git
cd laptrace
deploy/deploy.sh --dry-run   # what it would install, changes nothing
deploy/deploy.sh             # build, install, start laptrace.service
```

Then open <http://localhost:8420>. `deploy/deploy.sh` builds the server, bridge
and website into `~/laptrace` (set `LAPTRACE_DIR` to change it), installs the
bridge into the AC prefix (and into the EVO, ACC and AC Rally ones when found) and the CSP app into AC, installs systemd user units
(the server, a nightly backup, the race-engineer voice, the pit wall
auto-open on KDE Plasma) and starts them. Settings go in `deploy/deploy.env`
(see [deploy/deploy.env.example](deploy/deploy.env.example)): the install
folder, your Steam library, and an ssh host if you build on another computer
and deploy to the PC running the game.

Linux details — Proton launch options for the bridge, uinput,
KWin rules, PipeWire audio, systemd: [docs/linux.md](docs/linux.md).

## Install on Windows

Windows support is being built: the server and the bridge
run natively, game folders come from Steam's registry entries, autostart is a
scheduled task, and key input uses Windows' own APIs. Until the installer lands,
build from source with Rust and Node.js:

```powershell
cargo build --release -p laptrace-server
cargo build --release -p laptrace-bridge
cd web; npm install; npm run build; cd ..
.\target\release\laptrace-server.exe --web-dir web\dist
```

Then open <http://localhost:8420>. Details: [docs/windows.md](docs/windows.md).

## Safety notes

- **Auto-start presses keys.** The EVO launcher can drive the game's menus
  with key presses; it checks that the game window is in front before every
  key and stops if you switch away.
- **Game files.** laptrace reads the game folders and writes only to your
  saves, setups and its own bridge/app folders, and refuses EVO save writes on
  a game build it has not checked. Back up your saves before trying the
  launchers on a new game version.
- **Bass shakers** follow telemetry from any running server. Run test servers
  with `LAPTRACE_SHAKER=off`.
- **The RL driver does not drive the car.** Driving the car in the game through
  a virtual gamepad (takeover, demo lap, pit start, calibration) is
  experimental, unsupported and left out of normal builds. It exists only
  with the cargo feature `real-driver` (`LAPTRACE_FEATURES=real-driver` in
  `deploy/deploy.env`); `LAPTRACE_REAL_DRIVER=off` turns it off again at run
  time. Never use it online. See [docs/ml-driver-live.md](docs/ml-driver-live.md).
- **Heavy work while you drive.** Building, deploying and GPU training wait
  while a game is running (the game lock, see [Health log](docs/guide/settings-and-system.md#pc-health-log)).

## Development

```sh
cargo test -p laptrace-server
cargo build --release -p laptrace-bridge --target x86_64-pc-windows-gnu   # on Linux
cargo run -p laptrace-server --example fake_ac    # synthetic AC feed (8 cars, race)
cargo run -p laptrace-server --example fake_acc   # ACC; FAKE_GAME=evo for AC EVO
cargo run -p laptrace-server --example replay_ac  # recorded laps as a live race (screenshots)
cd web && npm install && npm test && npm run build
tools/check-public.sh                              # no personal paths or names in the tree
```

More: [CONTRIBUTING.md](CONTRIBUTING.md). Topic docs are in [docs/](docs/).

## Sharing a lap with a friend

Each lap on the laps page has a **⤓** link: it downloads the lap as one
`<track>-<car>-<driver>-<time>.laptrace.json.gz` file (every sample, the lap and
sector times, and the setup when it was captured). Send that file however you
like.

Your friend clicks **Import lap…** on their laps page and picks the file (several
at once is fine). The lap shows under the same car and track with the driver's
name and a *shared* badge, and their laps gain a **vs <driver>** link that opens
the usual compare page (charts, map, corner views, coach, setup diff). A shared
lap never becomes your PB, live reference or ideal lap, and importing the same
file twice keeps one copy. Both of you need the same car and track for the
comparison to line up.

API: `GET /api/laps/{id}/export` (`?gz=0` for plain JSON), `POST /api/laps/import`
with the file as the body.

## Support

laptrace is free and always will be. If it helped your driving and you'd like to say thanks, you can [buy me a coffee on Ko-fi](https://ko-fi.com/mightyhunter98857). Bug reports, Windows test results and pull requests help just as much.

## Licence

laptrace is free software under the GNU General Public License v3.0 — see
[LICENSE](LICENSE). Third-party components and content: [NOTICE](NOTICE).
Assetto Corsa, Assetto Corsa EVO, Assetto Corsa Competizione and Assetto Corsa
Rally are trademarks of their owners; laptrace is not affiliated with Kunos
Simulazioni or 505 Games.
