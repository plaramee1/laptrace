# Getting started

laptrace records every lap you drive in Assetto Corsa, AC EVO, ACC and AC Rally, and shows them in a web page that runs on your own PC. This page takes you from nothing to your first recorded lap: what you need, how to install it on Linux or Windows, what happens the first time you open it, how to see it on a phone or tablet, and how to connect each game.

Nothing leaves your PC. There is no account and no cloud.

**On this page**

- [What you need](#what-you-need)
- [How it fits together](#how-it-fits-together)
- [Install on Linux](#install-on-linux)
- [Install on Windows](#install-on-windows)
- [First run](#first-run)
- [Open it on a phone or tablet](#open-it-on-a-phone-or-tablet)
- [Set up each game](#set-up-each-game)
- [Check that it works](#check-that-it-works)
- [Safety notes](#safety-notes)

## What you need

**Required**

- A PC that runs your sim, with **Linux** (the games under Steam's Proton) or **Windows**. Both are supported and use the same server, pages and data.
- At least one of the games, installed through Steam: Assetto Corsa, AC EVO, ACC or AC Rally. On Linux, GE-Proton is recommended for EVO and AC Rally.
- For Assetto Corsa: **Content Manager** and **Custom Shaders Patch** (CSP). They are needed for the in-game laptrace app.
- A web browser. Any browser in the house works.

**Optional**

| Extra | What it adds |
|---|---|
| NVIDIA GPU | A fast engineer voice (it runs on the CPU too, slower). Needed for the RL driver's training. |
| OBS Studio 28 or newer | Screen recordings synced to your laps. See [video-and-obs.md](video-and-obs.md). |
| Ollama | The written "3 things to work on" debrief. The default model is `gpt-oss:20b`. |
| The ntfy app on your phone | A summary message when a session ends. See [settings-and-system.md](settings-and-system.md#session-summary-on-the-iphone-and-message). |
| An audio output and bass shaker | Tactile feedback. See [shakers.md](shakers.md). |
| A wheel with a free button | Push-to-talk to the engineer. |

**Only if you build from source**

- Linux: Rust (stable, through rustup) with the `x86_64-pc-windows-gnu` target and MinGW-w64 (the bridge is a Windows program that runs inside Proton), Node.js 20 or newer, `rsync`, systemd user services, and `uv` for the voice's Python environment.
- Windows: Rust (rustup, MSVC toolchain) and Node.js 20 or newer.
- Windows, for the optional voice and ML parts: Python 3.12 from python.org, with "Add to PATH" ticked.

## How it fits together

```
game (shared memory) -> laptrace-bridge --UDP--> laptrace-server --HTTP/WebSocket :8420--> browser
```

- The **bridge** (`laptrace-bridge.exe`) is a small program that reads the game's telemetry and passes it on. On Linux it runs inside the game's Proton session. On Windows it runs beside the game.
- The **server** (`laptrace-server`) records laps, runs the engineer and serves the website on port 8420.
- Your **browser** shows the pages. Open `http://localhost:8420` on the PC.

Only port 8420 is meant to be reached from other devices. The bridge talks to the server over UDP on the PC itself (port 8421). The voice service (8422), Ollama (11434) and OBS (4455) are also local.

## Install on Linux

You can build it from source with the deploy script (the way most people will), or run the packaged tarball.

### From source with deploy.sh

```sh
git clone https://github.com/plaramee1/laptrace.git
cd laptrace
deploy/deploy.sh --dry-run   # shows what it would install, changes nothing
deploy/deploy.sh             # builds, installs and starts laptrace.service
```

Then open <http://localhost:8420>.

What the script does:

- Builds the server, the bridge and the website into `~/laptrace` (set `LAPTRACE_DIR` to change the folder).
- Installs the bridge into the Assetto Corsa Proton prefix and the laptrace app into AC's `apps/lua/laptrace` folder.
- Installs and starts four systemd user units: `laptrace.service` (the server), `laptrace-backup.timer` (a nightly backup at 04:30), `laptrace-voice.service` (the engineer's voice; the first install downloads about 3 GB) and `laptrace-pitwall.service` (opens the pit wall on a chosen monitor when the game connects; KDE Plasma).
- Refuses to run while a game is running, because building next to a game can freeze a PC. `--even-if-game` overrides that.

Settings go in `deploy/deploy.env`. Copy `deploy/deploy.env.example` and uncomment what you need: the install folder (`LAPTRACE_DIR`), your Steam library's `steamapps` folder (`LAPTRACE_STEAM_LIBRARY`), the monitor for the pit wall (`PITWALL_OUTPUT`, as listed by `kscreen-doctor -o`), and an ssh host (`LAPTRACE_DEPLOY_HOST`) if you build on one computer and deploy to the PC running the game. To update later, run `deploy/deploy.sh` again from a clean checkout. It installs what is committed, not your uncommitted edits.

### The packaged tarball

The project's release workflow builds `laptrace-(version)-linux-x64.tar.gz` with the server, the bridge, the website, the voice and ML folders, and the in-game app. At the time of writing no release has been published, so building from source is the usual route.

1. Unpack it and run `./laptrace-server`, then open `http://localhost:8420`.
2. The first visit opens the [setup page](#first-run). It lists the games it found and can install the voice and the ML driver into Python environments (it needs `python3` with `venv`).
3. To start it at login, write a systemd user unit with `ExecStart=/path/to/laptrace-server`, `Restart=on-failure` and `WantedBy=default.target`, then run `systemctl --user enable --now laptrace`.
4. Start the bridge with each game and copy the in-game app (see [Set up each game](#set-up-each-game)).

More Linux detail (Proton launch options for the bridge, uinput, KWin rules, PipeWire audio, systemd): [../linux.md](../linux.md).

## Install on Windows

Windows is supported. The server and the bridge run natively, laptrace finds your games through Steam's registry entries, and the pages and data are the same as on Linux. A few features have not yet been tried on a real Windows PC with the games installed: the auto-start key presses, the wheel watch, and the audio for shakers and push-to-talk (see [../windows.md](../windows.md), [../windows-input.md](../windows-input.md) and [../windows-audio.md](../windows-audio.md)). There is no signed installer. The zip plus `install.ps1` is the installer for now.

### From the zip

The project's release workflow builds `laptrace-(version)-windows-x64.zip`. At the time of writing no release has been published, so you may need to build from source (below) or take the zip from the release workflow's run on GitHub.

1. Unzip the folder somewhere it can stay, for example `C:\laptrace`.
2. Right-click `install.ps1` and choose **Run with PowerShell**. It needs no administrator rights. It adds a Start menu entry (**laptrace**) and a Startup shortcut so laptrace starts when you log in, then starts laptrace and opens `http://localhost:8420` on the setup page.
3. On the [setup page](#first-run), check the game folders. Add the optional **Engineer voice** and **ML driver** if you want them (about 3 GB each; they need Python 3.12 from python.org with "Add to PATH" ticked). `setup-venv.ps1` does the same from a console.
4. To start it by hand later, use `start-laptrace.cmd` or the Start menu entry. It starts the server, a bridge for whichever game is running (it exits 10 seconds after the game closes), and the voice if you installed it.
5. For Assetto Corsa, copy the `csp-app-laptrace` folder to `(your Assetto Corsa folder)\apps\lua\laptrace`. This is what shows every car's position and the setup.

Your laps, settings, Python environments and logs live in `%LOCALAPPDATA%\laptrace`.

### From source

```powershell
cargo build --release -p laptrace-server -p laptrace-bridge
cd web; npm install; npm run build; cd ..
.\target\release\laptrace-server.exe --web-dir web\dist
```

Open <http://localhost:8420>. Run `laptrace-bridge.exe --game (ac|acc|evo|rally)` beside the game, natively (no Wine). To start the server at logon, create a scheduled task with `schtasks`; the exact command is in [../windows-platform.md](../windows-platform.md).

The optional pit wall auto-open on Windows is a separate script, `deploy\windows\pitwall-launcher.ps1` (see [launchers-and-mods.md](launchers-and-mods.md#pit-wall-auto-open)).

## First run

Open `http://localhost:8420`. On a fresh install, with no setup saved and no lap yet, laptrace sends you once to the **Set up laptrace** page. You can come back to it any time at `#/firstrun`.

1. Read the **Games** table. Each game shows **Found**, **Found (your folder)** or **Not found**. If a folder is wrong, paste the right one in its box.
2. Add the optional **Engineer voice** or **ML driver** if you want them and Python 3.12 is installed.
3. Press **Save**, or **Skip for now**. If it says "Restart laptrace to use the saved folders and installs.", restart it.
4. Go to **System → Health**. It should say "Everything is working." once a game is running and sending data. See [settings-and-system.md](settings-and-system.md#first-run-set-up-laptrace) for every field on the setup page and [the Health page](settings-and-system.md#health).

## Open it on a phone or tablet

The server listens on port 8420 on all of the PC's network addresses. Any phone or tablet on the same network can open it.

1. On the PC, check that `http://localhost:8420` works.
2. On the phone, open `http://(PC name or address):8420`. The pages meant for other screens are:
   - `http://(PC address):8420/#/phone`: the phone view, for a phone on the wheel.
   - `http://(PC address):8420/#/pitwall`: the pit wall, for a tablet.
   - `http://(PC address):8420/#/launch`: the phone launcher for EVO.
3. On an iPhone, open the page in Safari, tap Share, then **Add to Home Screen**, and open laptrace from the new icon for full screen.
4. Tap the **Keep screen on** chip so the screen does not sleep while you drive.

Tips:

- Rotate the phone to landscape for the phone view. It was designed on an iPhone XR (896 by 414).
- The browser's microphone only works at `http://localhost:8420` on the PC itself, not from the phone. Push-to-talk reads your wheel button and microphone on the PC, so it still works while you view the pit wall on a tablet.
- If the phone cannot connect, see [troubleshooting.md](troubleshooting.md#my-phone-or-tablet-cannot-connect).

More on the driving pages: [live.md](live.md).

## Set up each game

laptrace gets telemetry from the game through the bridge, so the bridge has to start with the game. On Windows laptrace's start script does that for you. On Linux you set it up once per game.

In the paths below, `(steamapps)` is the `steamapps` folder of the Steam library that holds the game. By default that is `~/.local/share/Steam/steamapps`.

### Assetto Corsa

- You need **Content Manager** and **Custom Shaders Patch**.
- **The in-game app.** The laptrace app in `csp-app/laptrace` adds every car's position, the splits, your assists and the setup. On Linux `deploy/deploy.sh` installs it into AC's `apps/lua/laptrace` folder. On Windows, or with the tarball, copy the `csp-app-laptrace` folder to that place yourself. The app has no window: once it is in the folder it runs by itself.
- **The bridge on Linux.** The deploy script puts `laptrace-bridge.exe` in `C:\laptrace\` inside AC's Proton prefix (`(steamapps)/compatdata/244210/pfx/drive_c/laptrace`). With GE-Proton, its `user_settings.py` can start it with every Proton run in that prefix. The exact line is in [../linux.md](../linux.md#assetto-corsa-one-time-setup).
- **The bridge on Windows.** Nothing to do. `start-laptrace.cmd` starts it when AC runs.
- After an update, restart Content Manager so the new bridge and app load. A red banner tells you when this is needed.
- Launch from the browser with the **AC** tab on the launch page. See [launchers-and-mods.md](launchers-and-mods.md#launch-ac).

### Assetto Corsa EVO

- **Linux.** EVO runs well on GE-Proton. Do not use GE-Proton's `user_settings.py` for the bridge, because that file applies to every game on that Proton version. Set it in EVO's own Steam launch options:
  1. Copy the bridge into EVO's prefix: make the folder `(steamapps)/compatdata/3058630/pfx/drive_c/laptrace` and put `laptrace-bridge.exe` in it. The deploy script keeps it updated once the folder exists.
  2. In Steam, open AC EVO → Properties → Launch options, and enter this on one line, with `(steamapps)` written out in full and any options you already had (such as `PROTON_ENABLE_WAYLAND=1`) before `%command%`:

     ```
     PROTON_REMOTE_DEBUG_CMD='(steamapps)/compatdata/3058630/pfx/drive_c/laptrace/laptrace-bridge.exe --game evo --wait-for AssettoCorsaEVO.exe' %command%
     ```
  3. Start a session and open `http://localhost:8420/debug`. The feed should say EVO and show about 330 updates a second on the physics page.

  The Launch EVO page shows whether Steam's launch options already start the bridge. To undo, remove the `PROTON_REMOTE_DEBUG_CMD=…` part.
- **Windows.** The bridge starts by itself.
- EVO publishes no sector times and no setup, so those parts of laptrace stay empty for EVO. Laps, charts, the engineer, setups from the game's presets, liveries and mods all work. See [launchers-and-mods.md](launchers-and-mods.md#launch-evo).

### Assetto Corsa Competizione

ACC is read from Kunos's documentation and has **not yet been checked in a live session**. Expect to check it yourself.

- **Linux.** Start ACC once, run `deploy/deploy.sh` (it copies the bridge into ACC's prefix), then copy the launch-option line from the **ACC** launch tab into Steam. Steps: [the bridge in ACC and AC Rally](launchers-and-mods.md#the-bridge-in-acc-and-ac-rally).
- **Windows.** The bridge starts by itself.
- ACC shows every car's position without the in-game app.

### Assetto Corsa Rally

AC Rally is read from the game's files and has had **little real driving** so far. Stages, splits and pace notes are built on that reading.

- **Linux.** Start AC Rally once, run `deploy/deploy.sh`, then copy the line from the **AC Rally** launch tab into Steam ([steps](launchers-and-mods.md#the-bridge-in-acc-and-ac-rally)). Try the GE-Proton build EVO runs on, or Proton Experimental. Steps and what to check are in [../ac-rally.md](../ac-rally.md).
- **Windows.** The bridge starts by itself.

## Check that it works

1. Start a game and get on track.
2. Open **System → Health**. The **Game data** row should show the game's name, a bridge version and "last packet 0.0 s ago". If it says **Down**, it shows the one-line fix for your game.
3. Drive a lap. Open **Analyse → Laps**. The lap appears, grouped by car and track.

If something is missing, go to [troubleshooting.md](troubleshooting.md).

## Safety notes

- **Auto-start presses keys.** The EVO launcher can drive the game's menus. It checks that the game window is in front before every key and stops if you switch away or touch the wheel.
- **Game files.** laptrace reads the game folders and writes only to your saves, setups and its own bridge and app folders. It refuses to write EVO saves on a game build it has not checked. Back up your saves before trying the launchers on a new game version.
- **Bass shakers** follow telemetry from any running server. If you run a second copy for testing, turn its shakers off with `LAPTRACE_SHAKER=off`.
- **The RL driver does not drive your car.** In the normal build it learns in a simulator built from your laps and gives coaching tips. See [rl-driver.md](rl-driver.md).
- **Heavy work waits while you drive.** Building, deploying and GPU training wait while a game is running.
- Never point a test copy of laptrace at your real database. Copy it first.

**See also:** [README.md](README.md), [live.md](live.md), [launchers-and-mods.md](launchers-and-mods.md), [settings-and-system.md](settings-and-system.md), [troubleshooting.md](troubleshooting.md), [../linux.md](../linux.md), [../windows.md](../windows.md).
