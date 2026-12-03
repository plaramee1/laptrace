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

## What it does

- **Laps.** Every lap is recorded with speed, pedals, gear, steering and
  position (sampled from the game's shared memory), and kept in one SQLite file.
  Personal bests per car and track, sector times, an ideal lap from your best
  sectors, sessions grouped as you drove them.
- **Compare.** Any two laps side by side: speed, throttle, brake, gear and
  delta charts, the track map, corner-by-corner views, the setup diff. Share a
  lap with a friend as one file and compare against theirs.
- **Live.** A dashboard and a pit wall page during the session, a phone view,
  a streaming overlay for OBS.
- **Race engineer.** Spoken calls during the session (gaps, rivals, strategy,
  fuel, corner coaching) with a local text-to-speech voice, and push-to-talk
  questions. Debrief after the session.
- **Practice tools.** Corner coach, brake points, lock-up and wheelspin
  detection, off-track and incident maps, consistency, progress over time,
  weekly challenge, achievements.
- **Launchers.** Pick a car, track and session for AC, ACC and AC EVO from the
  browser and start the game; EVO setups, liveries and mods.
- **Bass shakers.** Tactile feedback driven by telemetry (optional).
- **MoTeC export** of laps and sessions.
- **ML on your laps.** A driver trained by reinforcement learning in a lap
  simulator built from your own laps: its ghost laps to compare against, an
  ideal racing line on the maps, per-corner coaching tips, and a shadow mode
  that shows what it would have done while you drove. It never touches the
  game's controls: letting it drive the car in the game is an experimental
  development feature, not built by default (see below).

<!-- Screenshots: docs/screenshots/*.png (laps, compare, pit wall). -->

## Supported games

| Game | Telemetry | Notes |
|---|---|---|
| Assetto Corsa (with Content Manager + Custom Shaders Patch) | yes | the CSP app in `csp-app/` adds every car's position and the setup |
| Assetto Corsa EVO | yes | launcher, setups, liveries, mods; layouts checked against the game build in [docs/evo-launcher.md](docs/evo-launcher.md) |
| Assetto Corsa Competizione | yes | layout from Kunos's documentation, not yet checked in a live session |
| Assetto Corsa Rally | yes | stages, splits, pace notes — [docs/ac-rally.md](docs/ac-rally.md) |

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
bridge into the AC prefix and the CSP app into AC, installs systemd user units
(the server, a nightly backup, the race-engineer voice, the pit wall
auto-open on KDE Plasma) and starts them. Settings go in `deploy/deploy.env`
(see [deploy/deploy.env.example](deploy/deploy.env.example)): the install
folder, your Steam library, and an ssh host if you build on another computer
and deploy to the PC running the game.

Linux details — Proton launch options for the bridge, uinput,
KWin rules, PipeWire audio, systemd: [docs/linux.md](docs/linux.md).

## Install on Windows

Windows support is being built (#254, #255, #256): the server and the bridge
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
  while a game is running (the game lock, [docs/rig-health.md](docs/rig-health.md)).

## Development

```sh
cargo test -p laptrace-server
cargo build --release -p laptrace-bridge --target x86_64-pc-windows-gnu   # on Linux
cargo run -p laptrace-server --example fake_ac    # synthetic AC feed (8 cars, race)
cargo run -p laptrace-server --example fake_acc   # ACC; FAKE_GAME=evo for AC EVO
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

## Licence

laptrace is free software under the GNU General Public License v3.0 — see
[LICENSE](LICENSE). Third-party components and content: [NOTICE](NOTICE).
Assetto Corsa, Assetto Corsa EVO, Assetto Corsa Competizione and Assetto Corsa
Rally are trademarks of their owners; laptrace is not affiliated with Kunos
Simulazioni or 505 Games.
