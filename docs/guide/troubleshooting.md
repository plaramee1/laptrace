# Troubleshooting

Short answers to the questions people ask first. The best first move is nearly always the same: open **System → Health**. It checks every part of laptrace, and for each problem it prints a one-line fix with a **Copy** button. The coloured **Status** dot in the header shows the same thing from any page.

**In this FAQ**

- [No laps appear](#no-laps-appear)
- [The status dot is red or amber](#the-status-dot-is-red-or-amber)
- [Game data is Down, or no data arrives](#game-data-is-down-or-no-data-arrives)
- [A red banner says the bridge or in-game app is old](#a-red-banner-says-the-bridge-or-in-game-app-is-old)
- [Other cars are missing in Assetto Corsa](#other-cars-are-missing-in-assetto-corsa)
- [The engineer's voice is silent](#the-engineers-voice-is-silent)
- [Push-to-talk does not work](#push-to-talk-does-not-work)
- [My phone or tablet cannot connect](#my-phone-or-tablet-cannot-connect)
- [The shakers are silent](#the-shakers-are-silent)
- [ACC or AC Rally does not look right](#acc-or-ac-rally-does-not-look-right)
- [Launch EVO is blocked, greyed out or does nothing](#launch-evo-is-blocked-greyed-out-or-does-nothing)
- [Auto-start stopped partway](#auto-start-stopped-partway)
- [Launch AC or Launch ACC cannot find the game](#launch-ac-or-launch-acc-cannot-find-the-game)
- [The phone summary never arrives](#the-phone-summary-never-arrives)
- [OBS video is missing or out of sync](#obs-video-is-missing-or-out-of-sync)
- [My PC froze while I was driving](#my-pc-froze-while-i-was-driving)
- [Where is my data, and is it backed up?](#where-is-my-data-and-is-it-backed-up)
- [How do I restore a backup?](#how-do-i-restore-a-backup)
- [How do I remove laptrace?](#how-do-i-remove-laptrace)

## No laps appear

Work down this list. Most of the time it is one of the first three.

1. **Is data arriving?** Open **System → Health** and read the **Game data** row. If it says **Off** ("No game running") the game is not running. If it says **Down**, go to [Game data is Down](#game-data-is-down-or-no-data-arrives).
2. **Is recording paused?** On the pit wall the chip at the top reads **● REC** when laps are being saved and **⏸ Recording paused** when you paused it by hand. Click it to resume. Health shows the same as "Paused by hand: laps are not saved", and the search palette has a **Resume recording** action.
3. **Is it an EVO session type that is not recorded?** EVO sessions that are not practice, qualifying, race or hotlap (free roam, for example) are skipped. The chip reads "⏸ Not recording: EVO session type N (free roam?)". AC sessions are never filtered this way.
4. **Did you finish a lap?** laptrace splits laps when the game's lap counter ticks. A lap that does not start at the line is an out lap. A lap that began while laptrace was not yet recording is marked "recording started mid-lap".
5. **Is the Laps list hiding it?** Under **Analyse → Laps**, a **Show** row has chips **Pit/out**, **RL driver** and **Invalid**. By default laps of those kinds are hidden, and each chip shows how many it hides. Click a chip to show them. Also check the **Track**, **Car** and **When** filters, and **Show excluded (n)**. The counter "N of M laps" tells you how much is filtered out.
6. **Was the session excluded?** An excluded session stays stored but counts in no stat. Use **Show excluded**, then press **Restore** on the session. Sessions that look like tests (no valid lap, only 1 or 2 timed laps, and so on) are only excluded if you click **Exclude** when laptrace asks.

An empty list says "No laps yet. Drive a lap in AC and it appears here". That text is generic, and it applies to the other games too.

## The status dot is red or amber

Click the dot. Each item has a state chip, a detail line, and a fix command you can copy. **Health page** opens the full view.

- **Game lock** is information, never a problem.
- **PC health** goes amber at a GPU temperature of 83 °C or a CPU temperature of 85 °C, and red at 90 °C (GPU) or 95 °C (CPU). It also goes red after a GPU driver error ("Xid") in the last 10 minutes. See [My PC froze](#my-pc-froze-while-i-was-driving).
- **Backups** goes red when there is no backup, and amber when the last one is over 48 hours old or has not been copied elsewhere. See [Where is my data](#where-is-my-data-and-is-it-backed-up).
- **Voice** and **Bridge** are covered below.
- A missing wheel or shaker device is **Off**, not red, while no game is running.

If the dot is red and says "laptrace server not answering", the server itself is not running. On Linux check `systemctl --user status laptrace`. On Windows start laptrace from the Start menu.

## Game data is Down, or no data arrives

**Game data** is **Down** when a game is running but no telemetry reaches the server. The bridge, the small program that carries telemetry, is not running. The row prints the fix for your game:

- **EVO on Linux:** "Bridge not started: set EVO's Steam launch options to …". Put the `PROTON_REMOTE_DEBUG_CMD=…` line in EVO's Steam launch options. Steps: [getting-started.md](getting-started.md#assetto-corsa-evo).
- **AC:** "Bridge not running: quit and restart Content Manager, which starts it." On Linux with GE-Proton the bridge can also be started from `user_settings.py`. See [../linux.md](../linux.md).
- **ACC on Linux:** "Add the bridge to ACC's launch options: --game acc --wait-for AC2-Win64-Shipping.exe".
- **AC Rally on Linux:** the row has no ready-made fix text. The launch option is `--game rally --wait-for acr.exe,acr-Win64-Shipping.exe`. See [../ac-rally.md](../ac-rally.md).
- **Windows:** laptrace's start script starts a bridge for each game it sees running. Start laptrace with `start-laptrace.cmd` or the Start menu entry *before* the game, and leave it running. Logs are in `%LOCALAPPDATA%\laptrace`: `server.log`, and `bridge-(game).log` for each game.

To see what arrives, open the [debug page](settings-and-system.md#debug-page) (`/debug`). It says "no telemetry yet — start the game" when nothing has come in, and shows update rates when data flows. A working EVO feed shows about 330 updates a second on the physics page.

**Check** (amber) instead of **Down** means data arrives but something is out of date: see the next question.

## A red banner says the bridge or in-game app is old

The bridge and the in-game app load only when the game or Content Manager starts. After you update laptrace the old ones keep running. Restart as the banner says:

- "Old bridge running … restart Content Manager"
- "Old in-game app … restart AC to load the new in-game app"
- "… is newer than the server … deploy the server": the other way round. Update the server to match.

## Other cars are missing in Assetto Corsa

The timing table says "Other cars need the laptrace CSP app (apps/lua/laptrace)." The brake bias, TC, ABS and engine brake tiles show "–". Health shows **Check** with "in-game app not sending (no car list or setup)".

The laptrace app inside Assetto Corsa is missing or not running. It needs **Custom Shaders Patch**. Check that it is in AC's `apps/lua/laptrace` folder (the Linux deploy installs it; on Windows copy `csp-app-laptrace` there), then restart AC. The fix text reads "Restart AC with CSP on". See [launchers-and-mods.md](launchers-and-mods.md#the-laptrace-in-game-app-for-ac).

ACC and EVO publish every car's position through their own shared memory, so the map shows the field without the app. EVO has no sector times.

## The engineer's voice is silent

Check these in order.

1. **Is the engineer on?** It is off by default. On the pit wall, press the **Engineer OFF** button so it reads **Engineer ON**. The first click also unlocks sound in your browser. If you reload the page, a red "click to allow sound" may appear. Click it.
2. **Is the pit wall page open?** The server sends the audio to a browser that has the pit wall open. Keep that page open.
3. **Is the voice service running?** The Engineer bar says "voice ready" or "voice not running". Health has a **Voice (Kokoro + Whisper)** row. If it is **Down**, use its fix. On Linux that is `systemctl --user restart laptrace-voice`. On Windows it says to restart laptrace and names the log, `%LOCALAPPDATA%\laptrace\voice.log`.
4. **Is the voice installed?** On Linux the deploy installs it. On Windows or with the tarball, add **Engineer voice** on the [setup page](settings-and-system.md#first-run-set-up-laptrace). It needs Python 3.12 from python.org.
5. **Press Test** on the Engineer bar. It says "Radio check. Engineer on the pit wall." That tells you whether the voice and your sound work, even with no game running.
6. **Chattiness and timing.** **Minimal** only speaks the key calls. The engineer never speaks twice within 8 seconds, and it waits for a straight before non-urgent calls. The "Chatty" banter needs **Chatty**.
7. **The spoken debrief** needs the engineer on and the pit wall open. Otherwise it is "Written at (time), not spoken" and the text is kept on the session page.

More: [coaching-and-engineer.md](coaching-and-engineer.md).

## Push-to-talk does not work

Open Health and read the **Push-to-talk** row.

- "No talk button set": on the pit wall click **Set talk button**, then press the wheel button within 10 seconds.
- "(wheel) not found": turn the wheel base on. It is picked up within 2 seconds.
- "no microphone found": plug the headset in.
- "saved mic is gone": plug the saved microphone in, or pick another on the pit wall.
- The **Voice** row says Whisper is off ("push-to-talk cannot hear"): start the voice with Whisper on, then restart it.
- A press shorter than 300 ms is ignored. Recording stops by itself after 10 seconds.
- A browser microphone works only at `http://localhost:8420` on the PC, not from another device. The wheel button and microphone are read on the PC, so they work while a tablet shows the pit wall.
- On Windows a wheel button numbered above 32 cannot be the talk button.

## My phone or tablet cannot connect

1. On the PC, open `http://localhost:8420`. If that works, the server is fine. The problem is between the phone and the PC.
2. On the phone, use the PC's name or address and port 8420: `http://(PC address):8420`. Use `http`, not `https`. The phone and the PC must be on the same network.
3. The server listens on all network addresses of the PC on port 8420. If the PC's firewall blocks that port, the phone cannot reach it. laptrace does not change your firewall. Only port 8420 needs to be open to other devices.
4. The driving pages say "server unreachable — retrying" and reconnect by themselves once the server answers.
5. If the page opens but says "waiting for the game…", the connection is fine and the game is not sending data. See [Game data is Down](#game-data-is-down-or-no-data-arrives).
6. The **Link to** address in the phone summary only opens if the phone can reach the PC the same way.

Setup steps, including Add to Home Screen on an iPhone: [getting-started.md](getting-started.md#open-it-on-a-phone-or-tablet).

## The shakers are silent

Open **Car → Shaker**.

1. **Shakers on** is off by default. Tick it. The default is off so that it does not double SimHub's output.
2. Check **Mute** and **Volume** (the default is 35%).
3. Under **Output**, pick your own audio **Device**. The built-in default name belongs to the developer's PC. A saved device that is gone reads "(not found)".
4. Press each channel's **Test** button. It plays a tone for about a second even with no game running. If the test is silent, the problem is the device, the amp or the channel position, not telemetry.
5. Read the status chip. "Waiting for the car to be on track" means sound only plays while the game is live and telemetry is fresh. "Can't play: (error)" means the audio device failed. Check the amp is on and pick the output again. A lost device is reopened 10 seconds later.
6. Effects are quiet below about 20 km/h, so there is no road or slip rumble in the pits. Engine and Traction control are off by default. Check the on/off boxes and the **Strength** of each effect.
7. Health has a **Shakers** row with the same state. "Shakers are off on this server" appears on a test copy of laptrace or with `LAPTRACE_SHAKER=off`.

On Windows the shakers play through WASAPI. That path has been tested under Wine and not yet on a real Windows PC with the games. See [shakers.md](shakers.md) and [../windows-audio.md](../windows-audio.md).

## ACC or AC Rally does not look right

Both are supported but **not yet checked in a live session** by the author.

- **ACC:** the telemetry layout comes from Kunos's documentation. The Launch ACC page edits a file (`seasonEntity.json`) whose shape was never seen on a live ACC install, so pre-selection may say "Not pre-selected (start ACC once first)."
- **AC Rally:** laptrace reads the game's shared memory as the game's files describe it. Things that still need a real drive include the gear labels, the map scale, and whether the distance counter measures along the stage. A wrong-looking map or stage time may be a decoding gap, not your setup.

What to do: confirm data arrives on the [debug page](settings-and-system.md#debug-page), then check the bridge step in [getting-started.md](getting-started.md#set-up-each-game). If something looks wrong, open an issue on the repository and say which game build you used. Detail: [../ac-rally.md](../ac-rally.md), [../linux.md](../linux.md).

## Launch EVO is blocked, greyed out or does nothing

- "EVO is running. Choices can only be written while it is closed." Close EVO first. Launching is also refused if a game is already connected.
- **A red panel in the Drive box.** The update guard has not verified your EVO build, or a Steam update is waiting or under way. Press **Check again**. **Launch EVO without changes** starts EVO and writes nothing. See [the update guard](launchers-and-mods.md#evo-update-guard).
- **Pre-select in EVO** is greyed out. EVO's save cannot be rewritten exactly, or the build is not verified.
- "Pick once in EVO" next to a car or track means laptrace cannot write that choice yet. Pick it once in EVO.
- Something went wrong with the saves? **Restore last backup** puts back the newest backup.
- Mods cannot change while EVO runs or a Steam update is waiting.

## Auto-start stopped partway

By design it stops at once, and sends nothing more, when you touch the wheel, press a watched key or mouse button, switch window, or when the session starts or the menu changes. The message says what happened, for example "EVO is not the active window".

- Press **Test sequence** with EVO open on its main menu to try it again. You get 5 seconds to switch to EVO.
- "needs tuning" means the steps have not been tuned yet. Use **Edit steps**, or **Default steps** to reset them.
- Linux needs access to `/dev/uinput`, and KDE Plasma's KWin for the active-window check.
- Windows: run laptrace and EVO as the same normal user. Key presses cannot reach a game running as administrator. This path has not yet been tried on a real Windows PC.

See [launchers-and-mods.md](launchers-and-mods.md#auto-start-evo).

## Launch AC or Launch ACC cannot find the game

- "Assetto Corsa was not found on this machine (set LAPTRACE_AC_ROOT)." or "ACC was not found on this machine (set LAPTRACE_ACC_ROOT)." Point laptrace at the game folder on the [setup page](settings-and-system.md#first-run-set-up-laptrace), or set the variable. The list is in [launchers-and-mods.md](launchers-and-mods.md#game-folders-and-settings).
- "AC's Documents folder was not found: start AC once from Steam."
- "Start ACC once: its Documents folder does not exist yet…" and "Drive one session in ACC once: seasonEntity.json … is written then." Run the game once and try again.
- "AC or Content Manager is running. Close it to launch from here."

## The phone summary never arrives

1. It is off by default. In **Settings → Session summary on the iPhone**, tick **Send a summary when a session ends**, and press **Save**.
2. Press **Send test**. If the test works, the setup is right. If it fails, the card shows the error.
3. In the ntfy app, subscribe to the same topic and the same server as on the card.
4. A session must finish first. It ends when you stop in the pits for 2 minutes, the game has been closed for 30 seconds, or 10 minutes pass without a lap.
5. The link in the message opens only if the phone can reach the PC.

## OBS video is missing or out of sync

Open **System → Video**. The status line tells you whether OBS is connected ("OBS not connected: (error)") and recording. In **Settings → Video**, press **Test connection**, or use **Set up OBS for me** (close OBS first). Use the **Sync −50 / +50** buttons on the compare page for a small offset. Do not pause an OBS recording. Everything else is in [video-and-obs.md](video-and-obs.md).

## My PC froze while I was driving

Reboot, then open **System → Health** and look at the **PC** panel. Under **Before the last reboot** you see the previous start's last 15 minutes: GPU temperature and power, clocks, load, memory and any GPU driver ("Xid") errors, written to disk every 10 seconds so they survive the freeze. A GPU at its limit, a collapsing clock, memory near zero, or an Xid line points to a cause. A log that stops while everything looked normal points below the operating system (power supply, PCIe, BIOS).

To avoid freezes caused by laptrace's own heavy jobs, builds, deploys and GPU training wait while a game runs (the game lock). More: [settings-and-system.md](settings-and-system.md#pc-health-log) and [../rig-health.md](../rig-health.md).

## Where is my data, and is it backed up?

Everything is in one folder.

| System | Folder |
|---|---|
| Linux | `~/.local/share/laptrace` |
| Windows | `%LOCALAPPDATA%\laptrace` |

Your laps are the database file `laptrace.db` in that folder. Backups are in `backups/` (also `health/` for the PC log and `setup.json` for saved folders). A nightly job, `laptrace-backup.timer` on Linux at 04:30, makes a compressed copy, keeping the newest of each of the last 14 days and 8 weeks. Press **Back up now** on the Health page to make one right away. You can also copy the backups to another computer or a mounted folder with **Remote copy**. On Windows there is no nightly timer in the install, so use **Back up now** or run `laptrace-server backup`. Copying to another machine uses rsync, which is not on Windows yet; a local folder works.

Details: [settings-and-system.md](settings-and-system.md#backups-and-restore) and [../backup.md](../backup.md).

## How do I restore a backup?

`laptrace-server restore (backup file).db.gz (new file).db` unpacks a backup into a **new** file, checks it and prints the lap count. It never overwrites an existing file. To put a backup live on Linux: stop `laptrace.service`, move `laptrace.db`, `laptrace.db-wal` and `laptrace.db-shm` out of the data folder, restore into `laptrace.db`, and start the service again. Without the program, `gunzip -c (file).db.gz > laptrace.db` gives the same file. Step by step: [settings-and-system.md](settings-and-system.md#backups-and-restore) and [../backup.md](../backup.md).

## How do I remove laptrace?

Your laps stay in the data folder until you delete it. Make a copy of `laptrace.db` first if there is any chance you want them.

**Windows (zip install)**

1. Run `uninstall.ps1` from the unzipped folder. It removes the Start menu entry and the Startup shortcut and stops laptrace. Your laps and settings stay.
2. If you installed the pit wall auto-open, run `powershell -ExecutionPolicy Bypass -File deploy\windows\pitwall-launcher.ps1 -Uninstall`.
3. If you built from source and made your own scheduled task, delete that task.
4. Delete the unzipped folder, and delete `%LOCALAPPDATA%\laptrace` if you want the laps gone too.

**Linux**

There is no uninstall script. The deploy script created the items below. Remove them by hand.

1. Stop and disable the user units: `laptrace.service`, `laptrace-backup.timer` (and `laptrace-backup.service`), `laptrace-voice.service` and `laptrace-pitwall.service`. For each unit, run `systemctl --user disable --now (unit)`. The unit files are in `~/.config/systemd/user`.
2. Delete the install folder, `~/laptrace` by default.
3. Remove the bridge folder `drive_c/laptrace` from each game's Proton prefix, for example `(steamapps)/compatdata/244210/pfx/drive_c/laptrace`.
4. Remove the `PROTON_REMOTE_DEBUG_CMD=…` part from the games' Steam launch options, and the laptrace line from GE-Proton's `user_settings.py` if you added one.
5. Delete the in-game app folder `apps/lua/laptrace` inside Assetto Corsa.
6. If you used the pit wall auto-open on KDE Plasma, remove the `[laptrace-pitwall]` section from `~/.config/kwinrulesrc`. The deploy kept a backup of that file before changing it.
7. Delete `~/.local/share/laptrace` if you want the laps gone too.

**Changes laptrace made to your games and OBS**

- laptrace backs up before it writes. EVO saves are backed up under `evo-backups` and AC's `race.ini` under `ac-backups`, both in the data folder. **Restore last backup** on a launch page puts the newest back.
- EVO mods you installed with laptrace live in EVO's own `Saved Games/ACE/mods` and `ExternalLiveries` folders. Use **Remove** in the mod manager first if you want them gone.
- If you used **Set up OBS for me**, OBS keeps a copy of each file it changed in a `laptrace-backup` folder inside its own settings folder. Copy them back to undo. The change also made a "laptrace" profile and scene in OBS, which you can delete there.

**See also:** [getting-started.md](getting-started.md), [settings-and-system.md](settings-and-system.md), [launchers-and-mods.md](launchers-and-mods.md), [live.md](live.md), [shakers.md](shakers.md), [coaching-and-engineer.md](coaching-and-engineer.md), [video-and-obs.md](video-and-obs.md), [../linux.md](../linux.md), [../windows.md](../windows.md), [../backup.md](../backup.md), [../rig-health.md](../rig-health.md).
