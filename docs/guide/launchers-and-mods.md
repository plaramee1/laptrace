# Launchers and mods

The launch pages let you pick a car, track and session in the browser, then start the game, with that choice already set where the game allows it. There is one page each for AC EVO, Assetto Corsa, ACC and AC Rally. EVO also has a content browser, a mod manager for cars and liveries, and an optional auto-start that presses the menu keys for you. This page also covers the laptrace app that runs inside Assetto Corsa and the ghost car it draws.

Everything here changes game files, so read the safety notes at the end once.

**On this page**

- [The four launch pages](#the-four-launch-pages)
- [Launch EVO](#launch-evo)
- [Continue, favourites, suggested and weekly challenge tiles](#continue-favourites-suggested-and-weekly-challenge-tiles)
- [Ratings strip](#ratings-strip)
- [Session options (EVO)](#session-options-evo)
- [Livery picker (EVO)](#livery-picker-evo)
- [Auto-start (EVO)](#auto-start-evo)
- [EVO update guard](#evo-update-guard)
- [EVO content](#evo-content)
- [Mods (EVO)](#mods-evo)
- [Register all cars (EVO)](#register-all-cars-evo)
- [Launch AC](#launch-ac)
- [Launch ACC](#launch-acc)
- [Launch AC Rally](#launch-ac-rally)
- [Card pictures (ACC and AC Rally)](#card-pictures-acc-and-ac-rally)
- [The bridge in ACC and AC Rally](#the-bridge-in-acc-and-ac-rally)
- [Liveries you paint yourself](liveries.md)
- [Phone launcher](#phone-launcher)
- [Ghost in AC](#ghost-in-ac)
- [The laptrace in-game app for AC](#the-laptrace-in-game-app-for-ac)
- [Pit wall auto-open](#pit-wall-auto-open)
- [Game folders and settings](#game-folders-and-settings)
- [Safety notes](#safety-notes)

## The four launch pages

**What it is.** A tab strip, **EVO | AC | ACC | AC Rally**, sits at the top of every launch page. Each page shows cards, a **Drive** panel with your choices, and a progress strip that follows the game as it starts. The progress strip watches the live feed, so it moves when the game connects to laptrace.

**Open it.** **Drive** in the top bar (a direct link, no dropdown). The addresses are `#/evo/launch`, `#/ac/launch`, `#/acc/launch` and `#/rally/launch`.

| | EVO | AC | ACC | AC Rally |
|---|---|---|---|---|
| What laptrace writes to the game | EVO's own saves | AC's `race.ini`, the way Content Manager does | `Config/seasonEntity.json` and `Config/menuSettings.json` (values only) | nothing: you pick in the game's menu |
| Backed up first | yes | yes | yes | nothing to back up |
| Started through | Steam | Steam and Content Manager | Steam | Steam |
| Pictures on the cards | the game's own | the game's own | [see card pictures](#card-pictures-acc-and-ac-rally) | [see card pictures](#card-pictures-acc-and-ac-rally) |
| Favourites and stars | yes | yes | no | no |
| Needs | EVO installed | AC installed, and Content Manager | ACC installed | AC Rally installed |

EVO's layouts are checked against the game build. ACC and AC Rally launching still need checking in the games. Each page remembers the session type you picked last (EVO, AC and ACC).

**Tips and limits.** A launch page does not need a running game. The cards need the game installed. If the game is not found, the page tells you which folder setting to use (see [Game folders and settings](#game-folders-and-settings)).

## Launch EVO

**What it is.** You choose the car, livery, track, session type, weather and start time. For a race you also choose laps and AI cars. The other session types are listed below. **Launch EVO** writes your choice into EVO's own "last used" saves, after backing them up, so EVO's menus open on it. Then it starts EVO through Steam. EVO has no command line for this, so you still press Drive and Start inside EVO, unless you turn on [auto-start](#auto-start-evo).

![Top of the Launch EVO page: the EVO, AC and ACC tabs, a Continue tile, two Suggested tiles, a Save this pick tile and the ratings strip](../images/guide/launch.webp)
*The top of Launch EVO: the game tabs, the one-click tiles and the ratings strip.*

**Open it.** **Drive** → the **EVO** tab (`#/evo/launch`). The subtitle links to **EVO content and mods** and to **Setups**.

**Use it.**

- The **Drive** panel has these rows: **Car** (a **choose** link jumps to the car cards), **Livery** (only when the car has several), **Track**, **Session** (see [EVO session types](#evo-session-types)), **Weather** (tiles with the game's own pictures, or a dropdown) and **Start time**. For a race it adds **Laps** and **AI cars**. It also holds the [session options](#session-options-evo) and the **Focus** and **Train** rows, which belong to the coaching features (see [coaching-and-engineer.md](coaching-and-engineer.md)).
- Tick **Pre-select in EVO (backs up its saves first)**. It is on by default. It is greyed out when EVO's save cannot be rewritten exactly, or when the game build has not been verified.
- Tick **Auto-start the session (press Drive, Start, then Drive in the pit lane for me)** if you want the keys pressed for you.
- Press **Launch EVO**. **Restore last backup** puts back the newest backup of EVO's saves and asks first. A footer reads "Backups: N, last (time)".
- The progress strip reads Launched → Menu → Auto-start → In session (or "Auto-start off").
- Messages tell you what happened: "EVO is running. Choices can only be written while it is closed.", "Saved to EVO: … (backup …)." and "Steam asked to start EVO." If a car or track cannot be pre-selected the page says "Pick once in EVO".

**The track cards.** The heading reads "Tracks" with a count such as "N layouts for Practice". Each card shows the game's photo, the layout map, the country, the length and the driver limit. Tags say **In EVO now**, **Driven**, or **Pick once in EVO** (a layout laptrace cannot write yet). Use the search box ("Track, layout or country") and the **☆ Starred** filter.

**The car cards.** Each card shows the game's thumbnail, brand, year, class, power and mass, then "N km · N laps" and a race line ("N races · N wins · N podiums · N DNF"). Filters are a search ("Car or brand"), a class dropdown (All classes, Formula, Prototype, GT2, GT3, GT4, Cup, TCX, Race, Track, Road), a driven dropdown ("Driven or not", "Driven", "Not driven") and **☆ Starred**. Click a car for its detail panel: the livery strip, Driven, Laps, Sessions, Races, Wins, Podiums, DNF, Last driven, your best lap per track, your mastery and ratings for the car, and a **Compare with…** link to the car comparison (see [setups.md](setups.md)).

**Tips and limits.**

- EVO only. EVO is in Early Access, and laptrace is checked against specific game builds (see [the update guard](#evo-update-guard)).
- Launching is refused if a game is already connected.
- Not offered: fuel, tyres, setup, damage and grid slot. Writes are refused while EVO runs.
- laptrace reads EVO's `content.kspkg` read-only. The first load after a game update takes a few seconds while it reads the tables and pictures.
- A collapsed block at the bottom, **Steam launch options**, shows the command to put in Steam's launch options and whether yours already start the laptrace bridge ("start the laptrace bridge ✓" or "do not start the laptrace bridge"). Setup steps are in [../linux.md](../linux.md).
- Deep detail: [../evo-launcher.md](../evo-launcher.md).

### EVO session types

The picker lists **Practice**, **Hotlap**, **Hotstint**, **Superpole**, **Race** and **Race weekend**, plus any other mode EVO has saved on your PC.

**A greyed-out mode needs one start in EVO first.** laptrace copies what EVO itself saves for a mode; it does not invent it. Start the mode once in the game, close EVO, and it appears. The page says "start this mode once in EVO, then it appears here".

- **Practice** and **Race** work as described above, with length, laps, AI cars and AI settings.
- For the other modes laptrace sets the mode EVO's menu opens on, the car, the track and the weather. The start time can only be set when the mode has a single session. Session length and AI are set in EVO.
- The track list for those modes starts with the tracks EVO has saved for that mode, and may grow.

These other modes have not yet been checked in the game.

## Continue, favourites, suggested and weekly challenge tiles

**What it is.** A row of tiles above the card grids. Each one fills in the **Drive** panel in one click. A tile never launches the game by itself.

- **Continue** is your last launch.
- A **favourite** is a pick you saved, shown by name.
- **Suggested** tiles are car and track pairs closest to your next mastery level.
- **Weekly challenge** is this week's challenge car and track (see [laps-and-analysis.md](laps-and-analysis.md)).

**Open it.** Top of Launch EVO and Launch AC.

**Use it.** Click a tile to fill the panel. Click **+ Save this pick** and name it ("Name this favourite") to save your current pick. Click **×** on a favourite to delete it (it asks first). Click **☆** on any car or track card to star it, then use the **☆ Starred** filter to narrow the grids. Stars also appear on the EVO content lists and the track page.

**Tips and limits.** Favourites and stars are stored on the laptrace server, so your phone and your PC agree. EVO and AC favourites are kept apart. ACC has none. Tiles appear once you have launched, starred or earned some mastery data.

## Ratings strip

**What it is.** One strip under the tiles on Launch EVO with your overall **Race** rating, **Pace** rating (out of 3000) and **Safety** grade. For the car and track you have picked it adds **Pace here** and the rating for that class of race. The link **Ratings →** opens the full page (see [laps-and-analysis.md](laps-and-analysis.md)).

**Use it.** Pick a car and a track. The right-hand side updates. The strip is hidden until ratings arrive, and shows "—" or "no rated race yet" when you have no recorded laps or races.

## Session options (EVO)

**What it is.** Length, AI strength, AI driving style and the ten on/off assists, written to EVO's saves together with your pick.

**Open it.** Launch EVO → **Drive** panel.

**Use it.**

- **Length** in minutes (for sessions set in time, such as practice).
- For a race: **AI strength** (two numbers, 50 to 100, lowest first) and **AI driving** (**Safe**, **Normal** or **Competitive**).
- A collapsed **Assists** group reads "Assists N of 10 on · EVO's Custom preset". Each box can be on, off or "(free)", which leaves EVO's own value alone.
- A collapsed **Not offered yet** group lists what laptrace cannot write, such as fuel, tyres, setup, damage, stability control and grid slot.

**Tips and limits.** EVO only. Assists go into EVO's Custom preset, and only while that file can be rewritten exactly.

## Livery picker (EVO)

**What it is.** Every livery of the car shown as pictures, grouped by version. (To paint your own for AC or ACC, see [Liveries you paint yourself](liveries.md).) Click one to see it large and to pick it for the launch.

**Open it.** Launch EVO → **Drive** → **Livery** row, and the car detail panel ("N liveries · N versions").

**Use it.** Click a tile. A greyed tile says "EVO has no id for it yet: pick it once in EVO". When no livery can be chosen the row says "pick the livery in EVO itself".

**Tips and limits.** EVO only. Liveries you made in EVO's own customisation are not offered. A few liveries had no id at the last check, so they have to be picked once in EVO.

## Auto-start (EVO)

**What it is.** After **Launch EVO**, laptrace waits for EVO's main menu, checks that EVO is the front window, then presses Drive and Start and tries pit-lane keys until the car is on track. It is off by default. It remembers which pit-lane key worked and tries that first next time.

**Open it.** Launch EVO → **Drive** panel: the **Auto-start the session** checkbox, and a collapsed **Auto-start steps** group (it adds "· needs tuning" until the steps have been tuned).

**Use it.**

- Tick the box and take your hands off the wheel.
- In the steps group you can read the ordered step list, press **Test sequence** (runs the steps now, with EVO open on its main menu; you get 5 seconds to switch to EVO, or you can press it from the phone) and **Stop**.
- **Edit steps** opens the steps as JSON, with **Save steps** and **Default steps**.
- When the session starts the page shows "EVO used: (event · car · weather · time · length · N AI)". It warns for every value EVO did not honour ("(what): picked X, EVO used Y"), or says "Pre-selection honoured".

**Tips and limits.**

- It presses real keys. Before every key it checks that EVO is the active window and stops otherwise ("EVO is not the active window"). It stops at once, sending nothing more, if you touch the wheel (a button, or an axis moving more than 8%), press a watched key or mouse button, EVO's log shows a session starting, laptrace sees a live session, EVO leaves the main menu, a wait step times out, or you press **Stop**.
- On Linux it needs access to `/dev/uinput` and, for the window check, KDE's KWin on Plasma Wayland. The wheel watch uses evdev.
- On Windows it uses SendInput and the foreground-window check. It has not been tried on a real Windows PC with EVO yet. SendInput cannot reach a game running as administrator, so run both as the same normal user. Windows sees at most 16 joysticks and 32 buttons. See [../windows-input.md](../windows-input.md).
- Details: [../evo-launcher.md](../evo-launcher.md).

## EVO update guard

**What it is.** laptrace only changes EVO's saves on a game build that passed its checks. This protects your saves when EVO updates. The badge reads **Verified**, **Not verified**, **Not checked yet**, **Updating** or **Unknown**.

**Open it.** EVO content page (**Mods → EVO**, `#/evo`): "EVO build (id)" with a badge, **Check now** and the list of checks. When writes are blocked a red panel also appears in the Launch EVO **Drive** box.

**Use it.** The checks are the Practice, Race, Last session and Garage save round trips, the content package and tables, track data, the save layout in the game, assist settings and car liveries. They run by themselves when a launcher page or the EVO content page opens. Builds that passed are remembered. Press **Check now** (or **Check again** in the red panel) to run them again. **Launch EVO without changes** starts EVO and writes nothing. While blocked, **Launch EVO** and **Restore last backup** are disabled.

**Tips and limits.** EVO only. It also blocks while a Steam update is waiting or under way.

## EVO content

**What it is.** A read-only browser of what is in your EVO install, with the update guard, **Register all cars** and the mod manager above it.

**Open it.** **Mods → EVO**, `#/evo`. The title is "EVO content" and the subtitle reads "Build (id) · content.kspkg (size) · (install folder)", or "EVO not found". Header buttons: **Setups** (see [setups.md](setups.md)) and **Launch EVO**.

**Use it.** Two tables, "Cars" and "Tracks", count what is "built-in", "mod" and "driven". Columns are Name, From ("Built-in", "Mod", or "Not in game list (likely a packed mod)"), Driven and, for tracks, "Layouts driven". A **Filter** box and a dropdown (All, Built-in, Mods, Driven) narrow them. A section **Mods found elsewhere** and a collapsed **Where laptrace looks** list every folder it checked, with a tick or a dash.

**Tips and limits.** The built-in list is the game's own table, so it can name content that is not released yet. EVO only.

## Mods (EVO)

**What it is.** Install, switch on, switch off and remove EVO car mods and liveries without touching the game folder or `content.kspkg`. Files go to EVO's `Saved Games/ACE/mods` and `ExternalLiveries` folders. laptrace keeps a copy and the details in its own data folder.

**Open it.** EVO content page, the **Mods** box (summary "N installed · N on · (size)").

**Use it.**

- Drop a file on the area **Drop a mod here (zip, 7z, rar or .kspkg)**. Or press **Choose file…** (several files at once; each file is one mod) or **Choose folder…** (one folder is one mod). Or paste a direct link in "or a direct link to the file" and press **Install**.
- Each mod row shows the name, kind ("1 package", "livery" and so on), size, and a chip: **On**, **Off** or **Cut short**. Buttons: **Turn on**, **Turn off**, **Remove** (it asks first: "A copy is kept and can be put back.").
- Expand a row for its file list with checksums, conflicts ("Same file as (mod): …") and problems.
- **Added by hand** lists mods laptrace did not install. They are left alone and shown read-only.
- **Removed mods** lists what you removed. **Put back** brings one back, turned off.
- With no mods the page says "No mods installed. Cars and liveries only: laptrace does not install tracks."

**Tips and limits.**

- EVO only. Refused: tracks (loose folders and `.scene`), `content.kspkg`, `.kn5` mods, links that are not direct files, and bad names.
- Changes are blocked while EVO runs and while Steam has an update waiting or under way. A banner says so.
- A mod that clashes with one that is on, or with a file you added by hand, is stored but stays off.
- Multiplayer servers check modded cars, so versions must match theirs.
- Archives are unpacked with `bsdtar` (20 GB limit). Removed mods stay in `evo-mods-removed/` until you delete them by hand.

## Register all cars (EVO)

**What it is.** EVO only shows a car's id after the car has been picked once. This unattended run picks each missing car once in EVO's car list and checks EVO's saves after each, so every car becomes selectable in Launch EVO. Newer builds work out ids for liveries, so most cars are already selectable. This covers the rest. It writes nothing into EVO's files.

**Open it.** EVO content page, the **Register all cars** section ("N of M cars registered · N to do").

**Use it.**

1. Open EVO on its main menu.
2. Press **Start**. It works best from the phone. You get 5 seconds to switch to EVO.
3. Leave the wheel alone. A progress bar and status line show "N of M: (car)" and "about N min left".

Other controls: **Try one car** (runs the steps for one car as a check), **Stop**, a collapsed **Cars** list (a tick for registered, an arrow for the car being picked, `!` for where it stopped, a dot for to do), **Dry run** (the keys it would send) and **Edit steps** with **Save** and **Defaults**. A "needs tuning" tag stays until the steps have been tuned. **Start** continues from the first missing car.

**Tips and limits.** It presses keys like [auto-start](#auto-start-evo): it checks the focus and watches the wheel. It stops if you touch the wheel, switch window, a car does not match, a car takes over 90 seconds, or the run passes 90 minutes. Same Linux and Windows limits as auto-start.

## Launch AC

**What it is.** The same cards, stars and **Drive** panel as EVO, for Assetto Corsa. **Launch AC** writes your picks into AC's `race.ini` the way Content Manager does (keys laptrace does not set are left alone, and a backup is made). Then it starts the race through Steam and Content Manager, with your own assists and controls.

**Open it.** **Drive** → the **AC** tab (`#/ac/launch`). Subtitle: "Pick car, skin, track, session, weather and start time, then start Assetto Corsa."

**Use it.**

- **Drive** panel rows: **Car**, **Skin** (a picture strip, when the car has several), **Track**, **Session** (**Practice**, **Hotlap**, **Qualify**, **Race** or **Race weekend**).
- **Qualify**: length in minutes (default 15). **Race**: by **Laps** (1 to 500, default 5) or by **Time** (minutes). **Race weekend**: practice (default 10) and qualifying (default 15) in minutes, 0 to leave one out, then the race by laps or time.
- With AI (Qualify, Race, Race weekend): **AI cars** (up to the layout's pit boxes minus one; a layout with no AI line says "This layout has no AI line: you race alone."), **AI level** (0 to 100, default 90) and **Aggression** (0 to 100). A race also has **Start from**.
- Always: **Weather** (a dropdown; "As set up last"), **Start time** and **Air** (°C; the road temperature is worked out from it).
- Buttons: **Launch AC** and **Restore last backup**. A collapsed **What changes in race.ini** previews the change without writing. The progress strip reads Launched → Connected → On track. A footer reads "Backups: N, last (time)".
- Cards: tracks show a preview, an outline, "Last race", "N laps · best" and "No AI line". Cars show class, power, weight, skins, and laps, km and races. Filters: "Track, layout or country", "Car or brand", "All classes", "Driven or not", **☆ Starred**, and **Show all N** (60 cards are shown first).

**Tips and limits.**

- Hotlap, qualifying, race weekend and especially **race by time** have not yet been checked in the game. If a timed race ends at once, use laps.
- Needs AC installed and Content Manager. laptrace starts AC through Steam and Content Manager on purpose: an `acs.exe` started outside Steam hung on the PC laptrace was written on.
- Game content is read from the install and never written.
- Messages: "AC or Content Manager is running. Close it to launch from here." If AC's Documents folder is missing: "AC's Documents folder was not found: start AC once from Steam." If AC is not found: "Assetto Corsa was not found on this machine (set LAPTRACE_AC_ROOT)."
- Backups of `race.ini` are kept in an `ac-backups` folder next to the database.
- Details: [../ac-launcher.md](../ac-launcher.md).

## Launch ACC

**What it is.** Pick a car, track and session and start Assetto Corsa Competizione through Steam. laptrace writes the car and track into ACC's `seasonEntity.json` and the session into its `menuSettings.json`. It changes values in place, after one backup of both. You finish in ACC's own menu.

ACC launching has **not yet been checked in the game**. The **car** may not show as selected in ACC's menu: check it.

**Open it.** **Drive** → the **ACC** tab (`#/acc/launch`).

**Use it.**

- Rows: **Car**, **Track**, **Session**.
- Session types: **Practice**, **Hotlap**, **Qualify**, **Race** and **Race weekend**, each with its lengths in minutes. All but Hotlap take **Opponents** (up to the track's pit boxes minus one, at most 49), **AI strength** (80 to 100) and **Aggression** (0 to 100). A new pick starts at 20 minutes practice, 10 qualifying, 20 race, 20 opponents, strength 90, aggression 50.
- Buttons: **Launch ACC** and **Restore last backup** (puts both files back). **What changes in ACC's config** previews the edit.
- In ACC, go to **Single Player → Practice**, **Hotlap** or **Custom Race** (Qualify, Race and Race weekend are Custom Race). Check what is picked, then Drive.
- The progress strip reads Launched → Connected → On track.
- Track cards show country, length, pits and "Last in ACC". Car cards show class (GT3, GT4, GT2, Cup, ST, CHL, TCX), year, and laps, km and races.

**Tips and limits.** Warnings you may see: "Start ACC once: its Documents folder does not exist yet, so laptrace cannot pre-select. Launch still starts ACC.", "Drive one session in ACC once: seasonEntity.json … is written then.", and "Car: (note). Only the track will be pre-selected." If ACC is not found: "ACC was not found on this machine (set LAPTRACE_ACC_ROOT)." On Linux, [set up the bridge](#the-bridge-in-acc-and-ac-rally) or no telemetry arrives.

## Launch AC Rally

**What it is.** Pick a stage and a car, press **DRIVE**, and laptrace starts AC Rally through Steam. It does **not** pre-select anything: AC Rally keeps the event in its save game. The page tells you what to pick in the game's menu (Single Stage, the stage and the car).

**Open it.** **Drive** → the **AC Rally** tab (`#/rally/launch`).

**Use it.**

- The stage and car cards come from the list of files in your install. Rally names and surfaces are laptrace's own table. If a name differs from the game's menu, trust the game.
- **Continue** shows stage and car pairs you have driven, with runs and best time.
- Before DRIVE you can tick **Co-driver reads pace notes** and **Shakers on**. Pace notes need a finished run of that stage.
- DRIVE is refused while a game is running or sending data.
- The progress strip reads Launched → Connected → On stage.

**Tips and limits.** Launching from this page has not yet been checked with the game. See [../ac-rally.md](../ac-rally.md).

## Card pictures (ACC and AC Rally)

ACC and AC Rally keep their art where laptrace does not read it. A card shows, in this order:

1. **Your own picture.** Open **Card pictures** in the Drive panel and upload a JPEG or PNG. **Frame from my recording** takes one from a video of your own lap (the button only shows when there is one). **Reset** removes it.
2. **A free photo** of the real car or place from Wikimedia Commons, with the photographer and licence on the card. **Photo credits** at the foot of the page lists them all.
3. **Your line** from your own recorded laps, also shown as a small inset on a photo.
4. A plain tinted card with initials.

Some cars and tracks have no photo.

## The bridge in ACC and AC Rally

On Linux, the bridge carries the game's telemetry to laptrace. `deploy/deploy.sh` copies it into the ACC and AC Rally Proton prefixes once each game has been started once. Steam must also be told to run it:

1. Open the **ACC** or **AC Rally** launch tab. If the bridge is not set up, a box says **No telemetry will reach laptrace** and shows one line.
2. Press **Copy**.
3. In Steam: the game → **Properties** → **Launch options**. Replace the text with that line. It keeps the options you already had.
4. Start the game. The warning goes away once Steam has saved the option.

The line looks like this, with your Steam library written out (ACC):

```
PROTON_REMOTE_DEBUG_CMD='(steamapps)/compatdata/805550/pfx/drive_c/laptrace/laptrace-bridge.exe --game acc --wait-for AC2-Win64-Shipping.exe' %command%
```

The status dot, the Health page and the pit wall point you here too. laptrace only reads Steam's settings; it never changes them. On Windows there is nothing to paste.

## Phone launcher

**What it is.** A one-thumb launcher for EVO. Tiles, then one big button.

**Open it.** Not in the top bar: `#/launch`, or "Phone launcher" in search (Ctrl-K). Page title "Drive", header button **All cars** (goes to `#/evo/launch`). It is also offered as a big "Launch EVO — Continue or a favourite" button on Home when you open it on a phone, and as a pill on the [phone view](live.md) until the game runs. On your phone the address is `http://(PC address):8420/#/launch`.

**Use it.**

1. Tap a tile: **Continue**, a favourite by name, or **As in EVO**. Each shows the car picture, car, track and session.
2. Tap the big button. It reads **Drive**, then "Starting EVO…", then "EVO is running", then "In session". If another game is connected it says "(GAME) is running".

The page says "Auto-start is on." or "Auto-start is off: press Drive, then Start in EVO." It shows the progress strip, "EVO used: …" and mismatch lines, **Stop auto-start** and **Phone dash** (opens the phone view). It runs the same prepare, launch and remember calls as Launch EVO, and auto-start runs on the server if it is on. When the phone wakes it syncs again.

**Tips and limits.** EVO only. When EVO's save cannot be changed safely the page says "EVO's save can't be changed safely, so EVO opens on its last choice." The phone must reach the PC on your network (see [getting-started.md](getting-started.md)).

## Ghost in AC

**What it is.** The laptrace app inside Assetto Corsa draws a lap of your choice as a see-through car on the track, with its line ahead. It starts at the timing line together with your own lap, appears from your first timed lap and hides in the pit lane. It is drawn as a cyan, translucent box with a trail (4 seconds ahead, 1 second behind) and a text label. It fades out when your car is inside it.

**Open it.** Settings → **Ghost in AC** card (`#/settings`), and the **B as ghost in AC** button in the header of the compare page (AC laps only, saved laps only). After the click it reads **Ghost set ✓**.

**Use it.** In the card pick one:

- **Off**: no ghost.
- **My best**: your fastest valid lap in the car and on the track you are driving.
- **RL driver**: the RL driver's fastest lap on this track, in the same car if it has one (see [rl-driver.md](rl-driver.md)).
- **One lap**: type a lap number in **lap #**, or use the compare button. Any driver or car, on its own track.

The card says "Saved. AC picks it up within 5 s." A status line shows what AC last asked for: "AC asked N s ago for (track, car) — showing (label) · (time) (lap #id)", or "no ghost: (reason)", or "AC has not asked since laptrace started (start AC with the laptrace app)."

**Tips and limits.**

- Assetto Corsa with Custom Shaders Patch only. Not ACC, EVO or Rally.
- The in-game app asks `http://127.0.0.1:8420` every 5 seconds. That address is fixed, so laptrace and AC must run on the same PC with the default port.
- A ghost error switches only the ghost off. It never stops your telemetry.
- EVO's own ghost file is a separate, advanced feature: [../evo-ghost.md](../evo-ghost.md).

## The laptrace in-game app for AC

**What it is.** A small Custom Shaders Patch Lua app, `laptrace`, that runs inside Assetto Corsa. It has no window. In the background it:

- publishes every car's position, timing, splits, race position and flags (in the pit lane, AI, remote, valid), plus your inputs, about 30 times a second, for up to 64 cars. This is what lets the live map and timing table show the whole field;
- publishes your in-car settings (brake bias, TC and ABS mode, engine brake, diff, fuel, damage, water and oil temperature, fuel map) and the full setup, which feeds setup capture;
- draws the [ghost](#ghost-in-ac).

**Open it.** You do not open it. On Linux `deploy/deploy.sh` installs it into AC's `apps/lua/laptrace` folder. On Windows copy the `csp-app-laptrace` folder from the zip to `(Assetto Corsa)\apps\lua\laptrace` (see [getting-started.md](getting-started.md)).

**Tips and limits.** AC only, and it needs Custom Shaders Patch. ACC and EVO publish every car's position through their own shared memory. Without the app AC still records your laps, but the timing table says "Other cars need the laptrace CSP app (apps/lua/laptrace).", and the brake bias, TC, ABS and engine brake values show "–". After you update laptrace, restart AC or Content Manager so the new app loads. Until then a red banner appears (see [settings-and-system.md](settings-and-system.md#version-warning-banner)).

## Pit wall auto-open

**What it is.** A background helper. When a game connects, it opens the pit wall page in its own browser window on a monitor you chose. A minute after the game closes it closes that window, unless set to leave it. If you close the window by hand it stays closed until the game next connects after a break of over a minute.

**Open it.** Nothing to open. The [Health page](settings-and-system.md#health) shows its state: "Opens the pit wall when the game connects", or "Not installed".

**Use it.**

- Linux: `deploy/deploy.sh` installs it on KDE Plasma (a KWin window rule and the `laptrace-pitwall` user service). Set the monitor with `PITWALL_OUTPUT` in `deploy/deploy.env`. `kscreen-doctor -o` lists the output names.
- Windows: run `powershell -ExecutionPolicy Bypass -File deploy\windows\pitwall-launcher.ps1 -Install` (add `-Position 1920,0` for the monitor's top-left corner). No administrator rights needed. It opens the pit wall in an Edge or Chrome app window with its own profile. `-Uninstall` removes it.

**Tips and limits.** There is no on/off switch on a web page. The close-or-leave choice is set through the server's `/api/pitwall-launcher` address. See [../windows-audio.md](../windows-audio.md) for the Windows script.

## Game folders and settings

laptrace finds the games through Steam. If it looks in the wrong place, point it at the right folder on the [Set up laptrace page](settings-and-system.md#first-run-set-up-laptrace) or with these variables (they work the same on Linux and Windows).

| Variable | What it is |
|---|---|
| `LAPTRACE_STEAM_LIBRARY` | The `steamapps` folder that holds AC and EVO. Default on Linux: `~/.local/share/Steam/steamapps`. |
| `LAPTRACE_STEAM_DIR` | The Steam folder. |
| `LAPTRACE_EVO_DIR` | The EVO game folder. |
| `LAPTRACE_EVO_SAVED` | EVO's Saved Games folder (`ACE`). |
| `LAPTRACE_AC_ROOT` | The Assetto Corsa game folder. |
| `LAPTRACE_AC_DOCS` | AC's Documents folder. Setting it makes the launcher write `race.ini` there and never start the game, which is meant for testing. |
| `LAPTRACE_ACC_ROOT` | The ACC game folder. |
| `LAPTRACE_ACC_DOCS` | ACC's Documents folder. |
| `LAPTRACE_AC_SETUPS`, `LAPTRACE_ACC_SETUPS` | The setup folders (see [setups.md](setups.md)). |
| `LAPTRACE_EVO_GHOST` | `1` lets laptrace export a lap as an EVO ghost file. Advanced and unverified. |

How laptrace finds things on each system:

- Linux: the game's Proton prefix, `compatdata/(app id)/pfx/…`. The app ids are AC 244210, EVO 3058630, ACC 805550 and AC Rally 3917090.
- Windows: Steam's folder from the registry (`SteamPath`, else `C:\Program Files (x86)\Steam`) and `libraryfolders.vdf`; documents from your Documents and Saved Games folders.

The bridge, the small program that carries telemetry to the server, has to start with the game. On Windows laptrace does this for you. On Linux you set it up once per game. EVO's page shows whether Steam's launch options already do it. See [getting-started.md](getting-started.md) and [../linux.md](../linux.md).

## Safety notes

- **Painted liveries** are installed as new `lt_` skins; the game's own are never changed. See [liveries.md](liveries.md).
- **Auto-start and Register all cars press real keys.** They check the game window is in front before every key and stop if you switch away or touch the wheel, keyboard or mouse.
- laptrace reads the game folders. It writes only to your saves, setups, and its own bridge and app folders. It refuses to write EVO saves on a game build it has not checked.
- **Back up your saves before you try the launchers on a new game version.** laptrace also makes its own backup before each write.
- On Windows, the key presses of auto-start and the audio code have not yet been tried on a real Windows PC with the games installed.

**See also:** [getting-started.md](getting-started.md), [settings-and-system.md](settings-and-system.md), [setups.md](setups.md), [live.md](live.md), [troubleshooting.md](troubleshooting.md), [../evo-launcher.md](../evo-launcher.md), [../ac-launcher.md](../ac-launcher.md), [../ac-rally.md](../ac-rally.md), [../evo-ghost.md](../evo-ghost.md).
