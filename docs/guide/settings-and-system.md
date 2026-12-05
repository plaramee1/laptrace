# Settings and system

This page covers the System menu (Health, Settings, Debug), the status dot in the header, backups, the first-run setup page and the small helpers that make laptrace comfortable to live with: the search palette, keyboard shortcuts, the What's new list and the screen-on chip for phones.

Everything runs on your own PC. Nothing here sends data anywhere, except the optional phone summary (ntfy) and the optional copy of your backups to another computer, and you choose both.

**On this page**

- [Settings page](#settings-page)
- [Spoken debrief](#spoken-debrief)
- [Chatty engineer](#chatty-engineer)
- [Ghost in AC and Video cards](#ghost-in-ac-and-video-cards)
- [Appearance](#appearance)
- [Session summary on the iPhone and Message](#session-summary-on-the-iphone-and-message)
- [Health](#health)
- [Status dot](#status-dot)
- [Game lock](#game-lock)
- [PC health log](#pc-health-log)
- [Backups and restore](#backups-and-restore)
- [First run: Set up laptrace](#first-run-set-up-laptrace)
- [What's new](#whats-new)
- [Search palette](#search-palette)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Keep screen on](#keep-screen-on)
- [Version warning banner](#version-warning-banner)
- [Debug page](#debug-page)
- [Home page](#home-page)
- [Where your data lives](#where-your-data-lives)

## Settings page

**What it is.** One page of cards, top to bottom: **Driver** and **Pit wall** (the [idle screen](live.md#idle-screen)), **Spoken debrief**, **Chatty engineer**, **Ghost in AC**, **Video**, **Appearance**, **Session summary on the iPhone** and **Message**. There is no save-all button. Each card saves itself.

![The top of the Settings page with the Spoken debrief, Chatty engineer and Ghost in AC cards](../images/guide/settings.webp)
*Settings: Spoken debrief, Chatty engineer and Ghost in AC.*

**Open it.** **System → Settings** (`#/settings`). Two deep links scroll straight to a card: `#/settings/appearance` and `#/settings/video`.

**Tips and limits.** Some settings live on the page they affect, not here: the Engineer bar on the pit wall (see [coaching-and-engineer.md](coaching-and-engineer.md)), the Shakers page (see [shakers.md](shakers.md)), the **Remote copy** box on the Health page, and the checkboxes on the Laps, Mastery and Achievements pages.

## Spoken debrief

**What it is.** When a session ends, the engineer tells you in 20 seconds or less how it went. It says whether you set a personal best, your best against the previous best and against the simulated lap, the one or two corners that cost the most time ("Work on …", "Main thing to work on: mid-corner understeer."), and the kilometres you drove. It also scores your session focus.

A session counts when it has 3 or more timed laps. It ends when the game has been closed for 30 seconds, or you have been stopped in the pits or the menu for over a minute. A pause is not an end.

**Open it.** Settings → **Spoken debrief** (the first card). The same text also appears on the session page as "Engineer's debrief", and on the pit wall as a **Debrief** bar with an **x** (it shows for 15 minutes).

**Use it.** Pick **Off**, **Short** (the default) or **Full**. **Full** adds a second thing to work on ("Then …") and "N of M timed laps valid." A preview shows what your last session would sound like and how long it takes: "Your last session, about N s spoken." After a session a line tells you "Sent to the voice at (time)" or "Written at (time), not spoken".

**Tips and limits.**

- To hear it, the engineer must be on and the pit wall page must be open in a browser. The text is kept either way.
- The wording comes from a template over your numbers. A local language model may reword it, but only if it is already loaded and answers within 4 seconds, and only if the numbers stay the same.
- Needs at least one finished session with 3 timed laps. For the written "3 things to work on" report on a session page, see [coaching-and-engineer.md](coaching-and-engineer.md).

## Chatty engineer

**What it is.** At chattiness **Chatty**, the engineer adds short lines of encouragement and awareness: passes, the car behind, personal bests, clean laps, the flag. There is at most one every 30 seconds. They never come within 3 seconds of a spotter, flag, fuel, box, damage or position call, they are always the lowest priority, and they are dropped when stale. **Normal** and **Minimal** never say them.

**Open it.** Settings → **Chatty engineer**.

**Use it.** The card is a preview. Press **Show sample lines** (it becomes **Hide sample lines**) to read all the line types, grouped as Race, Practice, Qualifying / hotlap and Any session. Examples: "Good pass on (name)!", "Watch your back, (name) is closing.", "Nice and tidy, (n) clean ones." To turn the lines on, set chattiness to **Chatty** on the Engineer bar of the pit wall.

## Ghost in AC and Video cards

Two cards on this page are described elsewhere because they belong with their feature.

- **Ghost in AC** chooses which lap the laptrace app inside Assetto Corsa draws as a see-through car: **Off**, **My best**, **RL driver** or **One lap**. See [launchers-and-mods.md](launchers-and-mods.md#ghost-in-ac).
- **Video** holds the OBS connection, the recording folder, the storage limit, **Auto record** and the **Set up OBS for me** button. See [video-and-obs.md](video-and-obs.md).

## Appearance

**What it is.** A random picture from your own game screenshots behind every page, a new one each time you change page. It sits under a dark overlay with a slight blur so text and charts stay readable. Nothing is copied into laptrace's content. Resized copies are cached next to the database. If no picture is found you get the plain background. The full-screen driving pages (dashboard, pit wall, phone) paint their own background and never show it.

**Open it.** **System → Settings → Appearance** (`#/settings/appearance`).

![Appearance card in Settings: background picture switch, darkness, blur and folders](../images/guide/appearance.webp)
*Settings → Appearance, with the background picture off.*

**Use it.**

- Checkbox **Background picture** turns it on or off.
- Sliders **Darkness** (30 to 95%, default 78%) and **Blur** (0 to 20 px, default 6 px) preview live.
- **Prefer pictures of the car or track you drove last (by file name)** favours screenshots whose file name contains the car or track id, such as `Screenshot_ks_porsche_ks_laguna_seca.png`.
- **Look in the games' and Steam's screenshot folders** uses the built-in folders. The card lists the folders it checks, each with "N pictures" or "not found".
- **Your folders** is a text box, one folder per line.
- Buttons **Save** and **Another picture**. A total line reads "N pictures in all."

**Tips and limits.** It reads `.jpg`, `.jpeg` and `.png` files and rescans every 60 seconds. It looks in the screenshot folders of AC, ACC and EVO (Steam's per-user screenshot folders and the games' own folders). AC Rally is not in the built-in list. Add any other folder you like under **Your folders**.

## Session summary on the iPhone and Message

**What it is.** The notification feature. When a session ends, laptrace sends one push message through ntfy to your phone. It carries the track and car, laps, your best and any PB, the corners the coach sorted, the tyre pressure advice and your goals. A session ends when you stop in the pits for 2 minutes, the game is closed for 30 seconds, or 10 minutes pass without a lap. It is off by default, and nothing is sent anywhere while it is off.

**Open it.** Settings → **Session summary on the iPhone**, and the **Message** card below it. **Message** shows "The latest session, as it would be sent. Corners the coach sorted are added live." (or "No session yet.").

**Use it.**

1. Install the ntfy app on your phone (iPhone or Android).
2. Tick **Send a summary when a session ends**.
3. Fill in **Server** (default `https://ntfy.sh`; any http or https ntfy server works) and **Topic**. **Random** makes a private topic of `laptrace-` plus 16 letters and digits. Use a name nobody will guess. A topic may only use letters, digits, `-` and `_`, up to 64 characters.
4. **Link to** is the site address the push opens. Leave it empty to use this PC's name.
5. Press **Save** ("Saved. Summaries are on."), then **Send test** ("Sent to (address)").
6. In the ntfy app, press **+** and subscribe to the same topic. The card prints "In the ntfy app: + → subscribe to (topic)".

**Tips and limits.** **Send test** works without a recorded session. The link in the push only opens if the phone can reach the PC (see [getting-started.md](getting-started.md#open-it-on-a-phone-or-tablet)).

## Health

**What it is.** The answer to "is every part of laptrace working, and what is the one-line fix for what isn't?" The page refreshes every 5 seconds. The line under the title reads "Everything is working.", or "N parts need attention.", or "The laptrace server is not answering."

![The Health page: one row per part with a state chip and a fix command, then the Remote copy box](../images/guide/health.webp)
*The Health page. Problem rows carry a fix command with a Copy button.*

**Open it.** **System → Health** (`#/health`). The **Debug page** button in the corner opens the [debug page](#debug-page).

**Use it.** Each row has a state chip (**Off**, **OK**, **Check** or **Down**), the name, an **open** link where there is a page for it, a detail line and, for problems, a **Fix** command with a **Copy** button.

| Row | What it tells you |
|---|---|
| **Game data** | Which game, the bridge version, the in-game app version and how old the last packet is. **Off** says "No game running". **Down** means a game runs but no data arrives, and the fix names the cause: for EVO the Steam launch option, for AC "restart Content Manager", for ACC the launch option. **Check** means the bridge or in-game app is out of date, or (AC) the in-game app is not sending. |
| **Recording** | "Laps are saved", "Paused by hand: laps are not saved" (fix: click the REC chip on the pit wall), or the reason recording is skipped. |
| **Voice (Kokoro + Whisper)** | Whether the engineer's voice service answers. **Check** if Whisper is off, which means push-to-talk cannot hear you. |
| **Ollama (debrief)** | Whether the written-debrief model is pulled. The fix is `ollama pull (model)`. |
| **Shakers** | Turned off, ready, playing on a device, or an audio device error ("Check the shaker amp is on, then pick its output on the Shakers page"). |
| **Push-to-talk** | "No talk button set" (fix: on the pit wall click **Set talk button**, then press the wheel button), wheel base not found, no microphone, or the saved microphone is gone. |
| **Pit-wall launcher** | "Opens the pit wall when the game connects", or **Off** "Not installed" until you install it on Windows. See [launchers-and-mods.md](launchers-and-mods.md#pit-wall-auto-open). |
| **Backups** | The newest backup, its age and size, and the remote copy. **Down** "No backup in (folder)", **Check** "Last backup is late" (over 48 hours) or "local only: no remote copy set". |
| **Disk space** | Free space on the drive that holds the backups. **Check** under 10 GB free, **Down** under 2 GB. |

Below the rows are two panels: **Remote copy** (see [Backups and restore](#backups-and-restore)) and **PC** (see [PC health log](#pc-health-log)).

**Tips and limits.** A missing wheel or shaker device shows as **Off**, not red, while no game is running. On Windows the voice fix reads "Restart laptrace (Start menu > laptrace); its log is %LOCALAPPDATA%\laptrace\voice.log". The Ollama fix still names `systemctl`, even on Windows. If it shows an old Linux command that does not apply to you, ignore it.

## Status dot

On Linux it also lists a warning for ACC or AC Rally when that game has been started once but its Steam launch options do not start the bridge. See [Launchers and mods](launchers-and-mods.md#the-bridge-in-acc-and-ac-rally).

**What it is.** A coloured dot with the word **Status** at the right of every page header. Green means all is well, amber means something needs a look, red means something is down.

**Use it.** Click it for a small panel. It starts with "Everything is working", "Needs attention" or "laptrace server not answering", and a **Health page** link. Then it has one row per item with a state chip, a detail line, the fix command with **Copy**, and a link, **Fix ›** or **Open ›**. Hover the dot to see the problems as a tooltip. It sums up the **Game lock**, **PC health**, **Backups**, **Voice** and the **Bridge**, then adds any other Health row that needs attention.

**Tips and limits.**

- **Game lock** is information. It is never a problem.
- **PC health** turns amber at a GPU temperature of 83 °C or a CPU temperature of 85 °C. It turns red at 90 °C (GPU) or 95 °C (CPU), and red for a GPU driver error ("Xid") in the last 10 minutes. It shows "Unknown" when the health log is off or silent for over a minute.
- A missing wheel (Push-to-talk) or Shakers device is **Off**, not red, while no game runs.

## Game lock

**What it is.** While a game runs, nothing heavy starts on the PC: no deploy, no GPU training, no build. This protects your game. The PC laptrace was developed on froze hard four times in one day when EVO ran together with GPU training and compiling.

A game is spotted from the names of the running programs: `acs.exe` or `acs_x86.exe` (AC), `AssettoCorsaEVO.exe` (EVO), `AC2-Win64-Shipping.exe` (ACC) and `acr.exe` (AC Rally). It never reads command lines.

**Open it.** The **Game lock** line on the Health page's **PC** panel and on the RL driver page, and the **Game lock** item in the status dot. It reads "No game running: training, builds and deploys may run." or "(game) running since (time), on track: training, builds and deploys wait." ("in the menus" when you are not on track).

**Use it.** There is nothing to switch. If you must override it on the command line:

- `deploy/deploy.sh` refuses (exit code 3) while a game runs. `--even-if-game` overrides it, and `--dry-run` only notes it.
- The training scripts in `ml/` refuse the same way. `LAPTRACE_IGNORE_GAME=1` skips the check, and the training scripts have a documented wait-instead option. While a job runs, a game starting stops it, and it can resume from its checkpoints.

**Tips and limits.** All four games.

## PC health log

**What it is.** A log that survives a freeze. Every 10 seconds laptrace writes one line with each GPU's temperature, power, clocks, load and video memory, any new GPU driver ("Xid") errors from the kernel log, the CPU temperature, the load average, free memory and swap, and which game runs. Each line is written to disk at once, so the last samples before a freeze are still there after the reboot. Files older than 24 hours are removed (about 4 MB a day).

**Open it.** Health page → **PC** panel. Buttons **1 h**, **6 h** and **24 h** set the range. You see the game-lock line, the newest values as chips (per GPU: temperature, power, clock, load; "CPU" temperature and load; "RAM" free of total and swap), and charts: **Temperature (°C)**, **GPU power (W)**, **GPU clock (MHz)**, **GPU load (%)**, and **Load average · free RAM (GB)**. Driver errors list under **GPU driver errors (Xid)**.

After a reboot a section **Before the last reboot** shows the previous start's last 15 minutes as a table and charts, the time of the last sample and how long nothing came.

**What to look for after a freeze.** A GPU temperature or power at its limit, a clock stuck or collapsing, memory near zero or swap climbing, or a driver error line. A log that stops with everything normal points below the operating system (power supply, PCIe, BIOS).
**Tips and limits.** It reads `nvidia-smi` (NVIDIA GPUs only), and on Linux the kernel log for driver errors and the CPU temperature sensor. A Windows equivalent of those two is not documented, so expect fewer values there. `LAPTRACE_HEALTHLOG=off` turns the sampler off. `LAPTRACE_HEALTH_DIR` moves the folder.

## Backups and restore

**What it is.** All your lap history is one SQLite file. A nightly job copies it safely while the server runs, checks the copy, compresses it and keeps the newest backup of each of the last 14 days and of each of the last 8 weeks. It can also copy those files to another computer.

**Open it.** Health → **Remote copy** panel, and the **Backups** row above it. In the terminal: `laptrace-server backup` and `laptrace-server restore`.

**Use it.**

- Press **Back up now** to run one immediately. On Linux the nightly job is `laptrace-backup.timer` (04:30, and it catches up if the PC was off). Run it by hand with `systemctl --user start laptrace-backup.service`.
- To copy backups elsewhere, type a target in the **Remote copy** box and press **Save**. The box's example reads `nas:laptrace-backups` and says "(empty = local only)". Use `host:folder` (rsync over ssh, so it needs an ssh key without a passphrase and no password prompts) or an absolute folder (a mounted NAS or another disk). The panel then shows "Last run N min ago: (file), (size), copied to (target)" and "Backups on this PC: (folder)".
- The other computer must be awake at 04:30. If it is not, that night's copy fails and the next run sends what is missing.

**Restore.** `laptrace-server restore (backup file).db.gz (new file).db` unpacks a backup into a new file, checks it and prints the lap count. It refuses to overwrite an existing file, so it cannot damage your live data. To put a backup in place on Linux:

1. `systemctl --user stop laptrace.service`
2. In `~/.local/share/laptrace`, move `laptrace.db`, `laptrace.db-wal` and `laptrace.db-shm` aside.
3. Run `~/laptrace/target/release/laptrace-server restore backups/(file).db.gz laptrace.db`.
4. `systemctl --user start laptrace.service`

Without the program, `gunzip -c (file).db.gz > laptrace.db` gives the same file. Full steps, including restoring from another computer: [../backup.md](../backup.md).

**Tips and limits.**

- The nightly timer comes with the Linux install. On Windows use **Back up now**, or run `laptrace-server backup` yourself. Backups to another machine use rsync, which is not available on Windows yet. A local folder works.
- The backup folder is `~/.local/share/laptrace/backups` on Linux. `LAPTRACE_BACKUPS` changes it.
- Deleting a session on its page asks first and notes that the nightly backup keeps a copy for 14 days.

## First run: Set up laptrace

**What it is.** A page that shows what laptrace found on this PC and lets you fix it. The subtitle reads "What laptrace found on this PC. Fix a folder if it is wrong, add the optional parts, then save."

**Open it.** `#/firstrun`. On a fresh install, with no setup saved and no lap yet, laptrace opens it once for you from the home page. After that you can still go to it by hand.

**Use it.**

- The **Games** table lists **Steam** (how many libraries it found, or "Not found") and **Assetto Corsa**, **Assetto Corsa Competizione** and **Assetto Corsa EVO**. Each has a chip, **Found**, **Found (your folder)** or **Not found**, and a folder box. Grey text in the box is the folder laptrace detected. Leave the box empty to use it. Paste a path to use another folder. Hints say "Start the game once to make its documents folder." and "Paste the game folder if it is in another place." AC Rally has no row.
- Under **Optional** you can install two parts, each about 3 GB:
  - **Engineer voice**: Kokoro speech and Whisper push-to-talk. It is fast with an NVIDIA GPU.
  - **ML driver**: PyTorch for training and the RL driver. It needs an NVIDIA GPU.
  Each shows a state (**Not installed**, **Installed**, **Needs Python 3**, "Failed at: (step)", or the running step) and a button: **Install**, **Reinstall** or **Try again**. A tail of the install log shows underneath. If a part is not in your package the row says **Not in this package**.
- Press **Save** to mark setup as done, or **Skip for now**. Saved folders go into `setup.json` in the data folder and are used as `LAPTRACE_*` settings at the next start. When a restart is needed the page says "Restart laptrace to use the saved folders and installs."

**Tips and limits.**

- The optional installs need **Python 3.12 from python.org** (on Windows, tick "Add to PATH"). Without it the page says "Python 3 was not found. Install Python 3.12 from python.org (tick "Add to PATH"), then reload this page."
- On Linux the deploy script already installs the voice for you. The optional installs here are for the packaged zip and tarball.
- For the full install, see [getting-started.md](getting-started.md).

## What's new

**What it is.** A dated list of what landed in laptrace, newest first, grouped by day ("Today", "Yesterday", then dates such as "Wed 2 Dec 2026"). Each entry has a title, one plain sentence, a **Try it ›** link to the page it concerns and a **PR #N** link to the change on GitHub.

**Open it.** The **What's new** link in the header, with a count badge (it shows "9+" past nine). The page is `#/whatsnew`.

**Use it.** The subtitle reads "N new since your last visit" or "Nothing new since your last visit". New entries carry a **new** chip. Opening the page marks everything as seen. That is remembered in your browser, so a different browser or phone starts fresh.

**Tips and limits.**

- Maintainers add one entry per merged change, so the list can run behind the code. For the full history use the repository's pull requests.
- Entries about driving the real car are hidden in the normal build, where that feature does not exist (see [rl-driver.md](rl-driver.md)).
- Older entries name the menus as they were then. Since the menu rework the RL driver is under **AI Driver**, video under **System**, EVO content under **Mods**, and Mastery, Ratings and Achievements under **Achievements**.

## Search palette

**What it is.** A keyboard-first quick-jump that fuzzy-searches pages, tracks, cars, car-and-track pairs, recent sessions and laps, and a few actions.

**Open it.** Press Cmd+K or Ctrl+K from anywhere, or click the **Search** button in the header. The button shows the key hint for your system. The dialog is called "Quick jump" and its box reads "Jump to a page, track, car, lap… or run an action".

**Use it.**

- Type. Every word you type must match (space-separated). An unordered letter match also works.
- Results are tagged **Page**, **Action**, **Track**, **Car + track**, **Car**, **Session** or **Lap**. What you picked before comes first, remembered in your browser. With nothing typed, actions come before pages.
- Move with the Up and Down arrows (or Ctrl+N and Ctrl+P). PageUp and PageDown jump 8 rows. **Enter** opens, **Esc** closes. The footer reads "↑ ↓ move", "↵ open", "Esc close".
- Actions: **Launch EVO** ("With its last choices · asks first": it confirms, refuses while EVO or another game runs, then opens the Launch EVO page); **Pause recording** or **Resume recording** ("Laps are being saved; live data keeps flowing" or "Laps are not being saved").

**Tips and limits.** Car, track and lap results exist only once you have recorded data. Two more actions, **Arm RL driver** and **Stop RL driver**, appear only in the experimental build that can drive the real car, which is off by default.

## Keyboard shortcuts

**What it is.** One-key jumps between pages, plus a help panel.

**Open it.** Press **?**, or click the **?** button in the header (tooltip "Keyboard shortcuts (?)"). The panel is titled "Keyboard shortcuts" and has a **Close** button.

**Use it.** Press **g**, then a letter within 1.5 seconds. They are ignored while you type in a field.

| Keys | Goes to |
|---|---|
| **g h** | Home |
| **g d** | Dashboard |
| **g p** | Pit wall |
| **g l** | Laps |
| **g s** | Sessions |
| **g o** | Progress |
| **g m** | Mastery |
| **g i** | Ratings |
| **g a** | Achievements |
| **g t** | Tracks |
| **g w** | Week |
| **g r** | Races |
| **g u** | Setups |

Other keys:

- **?** opens this help.
- **Esc** closes a menu or the help, and leaves a driving page (dashboard, pit wall, phone).
- **Space** on the compare page plays or pauses the replay.
- **Cmd+K** or **Ctrl+K** opens the [search palette](#search-palette).
- On the pit wall, the wheel button you chose with **Set talk button** is push-to-talk. A keyboard key works for testing.
- The top-bar menus open on hover or click and work with the arrow keys: Down opens, Left and Right switch menu.

## Keep screen on

**What it is.** A chip that stops a phone or tablet screen from going to sleep while a driving page is open. On plain `http://` pages the browser has no wake-lock feature, so laptrace plays a silent looping video instead. Starting it needs one tap.

**Open it.** On the phone view and at the bottom of the pit wall's map.

**Use it.** Tap the chip. It reads **Screen stays on**, **Tap to keep screen on** (the browser needs one tap first), **Can't keep screen on** (the browser refused: tap to try again) or **Screen can turn off**. The choice is remembered per browser. It defaults to on for the phone view and off for the pit wall.

## Version warning banner

**What it is.** A red banner across the top of every page. The bridge and the in-game app load only when the game (or Content Manager) starts, so after you update laptrace the old ones may still be running. The server compares versions and warns. The Health row **Game data** shows the same warning.

**Use it.** Restart the thing named in the message. The four messages are:

- "Old bridge running (vN, expected vM): restart Content Manager"
- "Bridge vN is newer than the server (vM): deploy the server"
- "Old in-game app (vN, expected vM): restart AC to load the new in-game app"
- "In-game app vN is newer than the server (vM): deploy the server"

**Tips and limits.** It only shows while a game is connected.

## Debug page

**What it is.** A plain live view for checking that telemetry arrives.

**Open it.** **System → Debug** ("raw packets"), or the **Debug page** button on Health. The address is `/debug` (no `#`). It is a separate page titled "laptrace · live debug".

**Use it.** The header says "connected · (game)", "no data for N s" or "no telemetry yet — start the game". Below are big **Gear**, **km/h** and **RPM** readouts, **Throttle** and **Brake** bars, and tables: **Lap** (current, last and best, completed laps, sector, track position, world position, in pit), **Session** (status, car, track, driver, maximum RPM, fuel, steering, tyres), **Feed** (how many updates per second each page of data arrives at, the age of the last packet, tyres off track) and **Recorded laps**. For example, a working EVO feed shows about 330 updates a second on the physics page.

**Tips and limits.** It needs a live session to show anything.

## Home page

**What it is.** The landing page. The **laptrace** name at the top left always brings you back (also **g h**). It has a greeting, the **Weekly challenge**, **Last session**, **What to work on next**, the week so far, recent sessions, your ratings, mastery progress and achievements, plus quick links to the Dashboard, Pit wall, Phone, Laps, Sessions and Progress. Laps and analysis are covered in [laps-and-analysis.md](laps-and-analysis.md).

**Tips and limits.** The **Health** card, below the last session, shows the same problems as the Health page. It reads "Everything is working" or "N parts need attention" and links to the Health page. On a fresh install the home page sends you once to [Set up laptrace](#first-run-set-up-laptrace). Cards fill in as data arrives. With no laps it says "No sessions yet. Drive some laps and the last one shows here."

## Where your data lives

**What it is.** One folder holds everything laptrace stores.

| System | Folder |
|---|---|
| Linux | `~/.local/share/laptrace` (or `$XDG_DATA_HOME/laptrace`) |
| Windows | `%LOCALAPPDATA%\laptrace` |

Inside: the database `laptrace.db`, `backups/`, `health/` (the PC log), `setup.json` (folders saved on the setup page), the voice and ML Python environments `venv-voice` and `venv-ml`, logs (such as `voice.log` on Windows), the cached background pictures, and the game launcher backups and caches (EVO saves in `evo-backups`, mod copies in `evo-mods`, and `evo-content-cache`). AC `race.ini` backups sit in `ac-backups` next to the database.

**Command-line options.** `laptrace-server [--http-port 8420] [--udp-port 8421] [--db (file)] [--web-dir (folder)]`, and the subcommands `backup` and `restore`. `LAPTRACE_WEB` or `--web-dir` points at the built website (the packaged downloads serve the `web` folder beside the program).

**Settings you can change with environment variables.**

| Variable | What it does |
|---|---|
| `LAPTRACE_BACKUPS` | The backup folder. |
| `LAPTRACE_HEALTHLOG=off` | Turns the PC health sampler off. |
| `LAPTRACE_HEALTH_DIR` | Moves the PC health log folder. |
| `LAPTRACE_VOICE` | The address of the engineer's voice service. Default `http://127.0.0.1:8422`. |
| `LAPTRACE_OLLAMA` | The address of Ollama. Default `http://localhost:11434`. |
| `LAPTRACE_DEBRIEF_MODEL` | The model for the written debrief. Default `gpt-oss:20b`. |

The game folder variables are in [launchers-and-mods.md](launchers-and-mods.md#game-folders-and-settings). How to remove laptrace is in [troubleshooting.md](troubleshooting.md#how-do-i-remove-laptrace).

**See also:** [getting-started.md](getting-started.md), [launchers-and-mods.md](launchers-and-mods.md), [troubleshooting.md](troubleshooting.md), [coaching-and-engineer.md](coaching-and-engineer.md), [video-and-obs.md](video-and-obs.md), [../backup.md](../backup.md), [../windows.md](../windows.md).
