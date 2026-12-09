# AC EVO launcher and mod manager

Phase 2 (launch, and pre-selecting car, track and session) is built: see
"Phase 2 as built" below. v0.2 (every track and car as cards, weather,
start time, car stats, read from EVO's own content tables) is in "v0.2 as
built" at the end. Phase 1: research, a design, and a read-only content browser (`#/evo`,
`GET /api/evo/content`, `crates/server/src/evomods.rs`). Nothing in this phase
writes to the game folder, the Proton prefix or Steam.

Inspected on 2026-11-30 on a Linux PC (Proton), EVO build 25170311 (Steam buildid), read-only.

## What is on disk

### Game folder

`<steamapps>/common/Assetto Corsa EVO`

`<steamapps>` is your Steam library's steamapps folder (by default
`~/.local/share/Steam/steamapps`).

| File | What it is |
| --- | --- |
| `AssettoCorsaEVO.exe` | the game, ~100 MB |
| `content.kspkg` | **all** game content in one 65 GB package (69,070,749,696 bytes) |
| `dxgi.dll`, `nvngx_dlssnr.dll`, `dlssnr-linux.addon64`, `ReShade.*` | the player's own additions on the PC inspected (ReShade / DLSS denoiser), not the game's |
| the rest | engine DLLs (cohtml UI, FMOD, v8, DirectStorage, Steam API) |

There are no loose `content/` folders and no `mods` folder. `content.kspkg` is
encrypted: the first bytes are noise, and the last 256 bytes are one 8-byte
pattern repeated (a XOR keystream over zero padding). The community format
notes (github.com/ntpopgetdope/ace-kspkg) describe a fixed 32 MiB file table at
the end, 0x100-byte entries, XOR-keyed. Checked against build 25170311 (v0.2,
below): the layout and key are unchanged but the table is now **64 MiB**, so
the last 32 MiB are padding. kspkg.app is a read-only viewer for Windows
and reports 117,470 files in v0.9.1; build 25170311 has 122,398.

Inside the package, paths are `content\cars\<id>\…` and
`content\tracks\<id>\…`, as the game's own log shows:
`content\cars\ks_ferrari_296_gt3\presets\preset_296gt3_mech_1.mechanicalcarpreset`,
`content\tracks\kyalami\kyalami.scene`.

### Documents folder (in the Proton prefix)

`<steamapps>/compatdata/3058630/pfx/drive_c/users/steamuser/Saved Games/ACE`
(the log prints `Documents Path: "C:\users\steamuser\Saved Games\ACE"`; it moved
there from `Documents/ACE` in 0.5.2)

| Path | What it is |
| --- | --- |
| `Logs/log-YYMMDD-HHMMSS.txt` | one per launch, plain text with some binary. Lists every car and track it loads |
| `Results/*.sessionresults.json` | per session: track, layout, every driver's car name, laps, best lap |
| `GameModes/*.gamemodesave`, `last_season.seasondefinition` | last chosen settings per mode, in a protobuf-like binary |
| `guid_map.carhashguid` | car hash to GUID map, protobuf, no names |
| `ProfileData/<guid>/…`, `AssistSettings/`, `input_*`, `video.videosettings` | profile and settings |
| `MoTec/<car>/<track>/*.ld` | MoTeC logs |
| `Replay/` | replays |
| `mods/` | **does not exist yet**. This is where packed car mods go (below) |
| `ExternalLiveries/` | **does not exist yet**. External liveries go here (below) |

There is no Steam Workshop folder (`steamapps/workshop/content/3058630`).

### Steam launch options (read from `~/.local/share/Steam/userdata/*/config/localconfig.vdf`)

```
PROTON_ENABLE_WAYLAND=1 PROTON_FORCE_NVAPI=1 WINEDLLOVERRIDES="dxgi=n,b" PROTON_REMOTE_DEBUG_CMD="…/pfx/drive_c/laptrace/laptrace-bridge.exe --game evo --wait-for AssettoCorsaEVO.exe" %command%
```

`steam -applaunch 3058630` applies these, so the bridge starts with the game
and no extra launch-time handling is needed.

### What the executable knows

`strings AssettoCorsaEVO.exe` turns up:

- **The built-in content table.** It is 71 car ids in a row, from
  `ks_abarth_695_biposto` to `ks_volkswagen_golf_r_mk8`. Directly after them
  come the track names `Brands Hatch` through `Watkins Glen International`, plus
  `Dealership`, `Garage` and `Startup`, which are menu scenes. The browser reads
  this table. It can name content the installed build does not ship yet (for
  example, Road Atlanta and COTA may be announced but not out), so "built-in"
  means "in the game's list", not "verified inside content.kspkg".
- **Command-line flags.** The only ones are `-log_file`, `-log_critical`,
  `-log_error`, `-log_warning`, `-log_info`, `-log_debug`, `-log_trace`,
  `-no_intro`, `-direct`, `-freeroaming_psw` and `-dx12_dred`. **None of them
  picks a car or track.** `-no_intro` skips the intro. `-direct` is
  undocumented; a guess is that it skips a launcher screen. The editor flags
  (`-Editor`, `-Modder`, "starts the editor in modder mode") belong to the SDK.
- **Mod hooks.** The executable has `ModdedCarContentData` (fields
  `display_name`, `brand`, `sub_tags`) and `ExternalLiveryData` (`car_guid`,
  per-slot `base_color_replacement_texture_path`, roughness, metalness,
  clearcoat, emissive and splat-map texture paths, `batch_name`). It also has
  the strings `External Liveries: Couldn't load {}` and a `livery_linker`.
  `STEAMUGC_INTERFACE` (Workshop) is linked, but it is probably just the stock
  Steam API.

## How EVO mods work (web, late 2026; EVO is still Early Access, 0.9.x, with 0.10 due 9 Dec)

- **Official SDK.** "Assetto Corsa EVO SDK – Editor Tool" shipped in 0.7 on
  3 Jun 2026. It makes **cars only**. Track and livery tools are promised later.
  0.8 added external livery support, and the server accepts modded cars (with a
  SHA check, so a client's car must match the server's byte for byte). 0.7.1
  fixed "packaged .kspkg mod cars not showing up".
- **Car mods.** The editor's "encrypt" step packs a car folder into one
  encrypted `<name>.kspkg`, which holds only what the mod adds or replaces. It
  is installed as `Saved Games\ACE\mods\<name>.kspkg`, directly in `mods`. The
  user creates that folder. Some packs add a `uiresources` folder beside it.
  Three install guides agree on this (evomods.gg, simracingcockpit.gg,
  crashmods.com). The game scans `mods` at start-up and its log says whether
  each package was recognised.
- **Liveries.** They go in `Saved Games\ACE\ExternalLiveries`, as JSON plus
  textures, matching `ExternalLiveryData`. Only one source says so.
- **Tracks.** There is no official track tool. Community tracks come as loose
  folders, and the game does not load them from `mods` alone. EvoForge's
  Patreon says registering a track means editing `content.kspkg`. **We will not
  do that.**
- **Dedicated server.** Cars go in `Saved Games\ACE-Server`, and the config is
  `server_launcher.json`.
- **No Workshop**, no manifest file documented, and no official way to say
  "mod" versus "built-in" other than where the file sits.
- **Community tools.** Content Manager, CSP and Pure do not work on EVO.
  - EvoForge (Windows) installs `.kspkg`, `.zip`, `.7z` and `.rar` files, has
    an off/on switch per mod, and backs up before it changes anything.
  - Ronin launcher has a server browser and auto-installs mods on join.
  - acedit and the TreCorsa export each come from a single, unverified source.

## What Content Manager does that applies

| CM feature | For EVO |
| --- | --- |
| Content browser (cars, tracks, skins, with previews) | Yes, but only names and ids. Previews and specs are inside encrypted packages |
| Install from drag-and-drop or URL, with conflict check | Yes for car `.kspkg` and liveries. Not for tracks |
| Enable or disable content | Yes: move a `.kspkg` between `mods/` and a laptrace-owned folder. Nothing in the game is changed |
| Quick drive (pick car, track, session, then start) | **No.** EVO has no command line or race.ini to start a session. Launch only |
| Presets | Not possible without writing the game's binary `GameModes` saves. Leave it out |
| Server browser and join with auto-download | Out of scope |

## Proposed design

### Phase 1 (this PR): read-only browser

- `GET /api/evo/content` reads, and never writes, the following:
  - the executable's content table (cached by size and mtime);
  - `Logs/*.txt` (car and track ids actually loaded) and
    `Results/*.json` (track layouts driven, car names);
  - mod locations: `Saved Games/ACE/mods`, `ExternalLiveries`, the Workshop
    folder, a `mods` folder or an extra `*.kspkg` beside the game;
  - the appmanifest build id;
  - Steam's launch options for 3058630, and whether they start the bridge.
- `#/evo` lists cars and tracks and marks each one as:
  - **Built-in**: in the game's list;
  - **Mod**: found in a mod folder;
  - **Not in game list**: seen in a log but not in the table, most likely a car
    inside a packed mod whose contents are encrypted.

  It also marks what has been **Driven**, lists mods with their size, shows
  every place it looked, and shows the launch command and launch options.
- Paths come from `LAPTRACE_STEAM_LIBRARY` (your Steam library's `steamapps`
  folder; default `~/.local/share/Steam/steamapps`). Each can also be set on its
  own with `LAPTRACE_EVO_DIR`, `LAPTRACE_EVO_SAVED` and `LAPTRACE_STEAM_DIR`.

### Phase 2: launch

Built; see "Phase 2 as built" at the end. The design note that "no car,
track or session picking" is possible was wrong: the game has no flag for it,
but its menus open on the last choice saved in `GameModes/`, and those saves
can be rewritten exactly.

### Phase 3: mods

Built; see "Phase 3 as built" at the end for where it differs from this design.

All writes are under `Saved Games/ACE/mods` and `Saved Games/ACE/ExternalLiveries`,
plus a laptrace-owned store at `~/.local/share/laptrace/evo-mods/`.

- **Install** (zip, folder or URL):
  1. Unpack into a temp dir with `zip`/`7z`, refusing absolute paths and `..`.
  2. Find the `*.kspkg`, any `uiresources/`, and any livery JSON and textures.
  3. Copy them into a store entry with `meta.json`: name, source URL, sha256,
     file list and date.
  4. Link them in by copying into `mods/` (hardlinks will not work if the
     store and the prefix are on different filesystems; check).
  5. Refuse if a file of the same name exists and is not ours (a conflict).
  6. Refuse loose track folders and say why.
- **Disable** moves the mod's files back out of `mods/` into the store. The game
  sees exactly what it saw before the mod was installed. **Enable** copies them
  back.
- **Remove** disables the mod, then deletes the store entry.
- **Never** touch `content.kspkg`, the game folder, or a file in `mods/` that
  laptrace did not put there. Such files show as "added by hand", read-only.
- **Only while EVO is not running.** Every write checks that the exe is not
  running.
- **Package contents.** A `.kspkg` is encrypted. To show which car a mod adds
  before first launch, either read its file table using the ace-kspkg notes
  (read-only, in Rust, after checking against the current build), or match the
  next log's `content\cars\<id>` lines after a launch. Start with the log.
- **Multiplayer note.** Servers SHA-check modded cars, so a mod's version must
  match the server's. Keep the sha256 in `meta.json` to make that visible.

## What is safe to change

| Place | Safe? |
| --- | --- |
| `Saved Games/ACE/mods/*.kspkg` and `uiresources/` that laptrace installed | Yes. This is the documented mod location, and the game only reads it |
| `Saved Games/ACE/ExternalLiveries/` entries laptrace installed | Yes, same reasoning |
| `~/.local/share/laptrace/evo-mods/` | Yes, ours |
| Steam launch options | No. Show them and tell the user what to paste; do not edit `localconfig.vdf` (Steam rewrites it and holds it open) |
| `content.kspkg` and anything else in the game folder | **No, never.** A Steam verify or update would overwrite it, and the SHA checks would break multiplayer |
| `GameModes/*.gamemodesave`, `GameModes/gamemode.lastgamemode`, `ProfileData/<guid>/OpenData/garage.drivergarage` | Yes, since phase 2, and only through `evolaunch.rs`: schemas from the exe, byte-exact round trip checked on every write, EVO closed, backup first (below) |
| `last_season.seasondefinition`, other profile and settings files | No. Not needed: the season file is what EVO writes when a session starts, not what the menu opens on |
| The Proton prefix outside `Saved Games/ACE` | No |

## Risks

- **EVO is Early Access.** The mod folder, the package format and the exe table
  can change with any update. 0.10 is due 9 Dec 2026. The browser fails soft:
  an empty table means no built-in list, not an error.
- **"Built-in" is the exe's list, not the package's contents.** It may include
  unreleased cars or tracks.
- **Encrypted mods** cannot be inspected without reverse-engineered format
  notes. Use the log after a launch instead.
- **Track mods need `content.kspkg` edits.** Out of scope: unsafe, and undone
  by every Steam update.
- **Launching from a systemd user service** needs the right display
  environment. Test on the game PC. The pit wall launcher already handles the
  same problem.
- **Two writers.** EvoForge or a manual install could also write to `mods/`.
  Only ever touch files recorded in our store.

## Still to check in the game

1. Open `#/evo`: are the 71 cars and 18 tracks right, and are Kyalami (GP Race,
   GP Time Attack) and Laguna Seca marked driven?
2. Phase 2: does `steam -applaunch 3058630 -no_intro` still start the bridge?
3. Phase 3: drop one known car mod `.kspkg` into `Saved Games/ACE/mods` by hand
   and launch. Does the car show up in game, and does the log name it?

## Phase 2 as built

`crates/server/src/evolaunch.rs`, the **Drive** box at the top of `#/evo/launch` (was `#/evo`).

### The save files and their schemas

`AssettoCorsaEVO.exe` embeds 92 `FileDescriptorProto`s (method in
`docs/evo-setups.md`). Concatenated into a `FileDescriptorSet`, `protoc
--descriptor_set_in=set.pb --decode=<Message>` decodes every save by name.
The ones that matter (all in `GameModeSelectionClientCommands.proto` unless
noted):

| File | Message | Fields used |
| --- | --- | --- |
| `GameModes/GameModeType_PRACTICE.gamemodesave` | `GameModeSave { type (2), sessions[] (3) }` | `sessions[0].track_item` |
| `GameModes/GameModeType_INSTANT_RACE.gamemodesave` | same | `sessions[0].track_item`, `duration` (2, laps when `duration_type` (3) = 2), `num_opponents` (7) |
| `GameModes/gamemode.lastgamemode` | `LastGameMode { type (1), weather_type (2), weather_data[] (3) }` | `type`: `GameModeType` (ClientCommandsUtil.proto) 3 = INSTANT_RACE, 10 = PRACTICE |
| `ProfileData/<guid>/OpenData/garage.drivergarage` | `DriverGarageData` (DriverManager.proto) | `selected_car_pguid` (4) = `PGUID { a (1), b (2) }` |

`TrackItem` is `nation` (1), `name` (2), `layout` (3), `image_path` (4),
`max_drivers` (5), `event_name` (6), `is_enabled` (7), `continent` (8),
`track_length` (9), `is_for_development` (10). The saves examined on 2026-11-30:
practice and race both on Kyalami GP (events "GP Time Attack" and "GP Race"),
race 5 laps, 9 AI, menu last on Instant Race, car the BMW M4 GT3.

**Round trip.** All four files (and the nested session and track item)
re-encode byte for byte, both with `protoc --decode | protoc --encode` and with
laptrace's own wire editor. The tests run on copies of the real files
(`crates/server/testdata/evo/`).

### What is not offered, and why (v0.1; see v0.2 below for what changed)

- **Cars EVO has never been given.** A car gets a GUID the first time it is
  picked in EVO; the log prints it (`onSetPlayerCurrentCarCommand: Set new car
  446c1040-13bd-a9cf-c0d9-02935ef9b082 content\cars\ks_bmw_m4_gt3\…`) and
  `guid_map.carhashguid` keeps it (254 entries, keyed by a 64-bit hash that is
  not FNV/MD5/SHA-1 of the obvious strings). So the car list is the cars in
  EVO's logs whose GUID is also in `guid_map`. On the PC inspected: Ferrari 296 GT3,
  BMW M4 GT3, Mustang GT3, Audi R8 LMS GT3 Evo II, Abarth 695. Logs are
  per-launch files; if EVO prunes old ones, a car drops off until it is picked
  again.
- **Tracks EVO has never had in a save.** A `TrackItem` carries nation,
  continent, length and the driver limit, which only the game's encrypted
  content knows. The list is every track item in the current saves and in
  laptrace's backups of them. A track seen only in the other session type is
  offered with its event name changed by EVO's pattern (`<layout> Time
  Attack` ↔ `<layout> Race`), marked "not yet picked for this session in EVO".
  The list grows as you pick tracks in EVO and laptrace backs the saves up.
- **Hotlap, Hotstint, Race Weekend.** No `GameModeType_HOTLAP` (or other) save
  exists yet, so there is no template to edit. Once one exists, adding it is a
  new `Mode` value.
- **Practice length, time of day, weather.** Left as EVO saved them.
- **AI list.** `num_opponents` is set; the `opponents[]` list is left alone
  (EVO's own save has 6 entries for 9 opponents, so it regenerates them).

### What happens on Launch EVO

1. If "Pre-select in EVO" is ticked and the pick differs from the saves,
   `POST /api/evo/prepare { mode, track?, car?, laps?, opponents? }`:
   - refuses if any process's command line names `AssettoCorsaEVO.exe` (this
     includes Proton's wrapper and the bridge waiting for it);
   - builds every new file in memory first. A file is only edited if parsing
     and re-encoding it unchanged gives back exactly its bytes; otherwise
     nothing is written, not even a backup;
   - copies the practice, race, last-mode and garage files to
     `~/.local/share/laptrace/evo-backups/<unix ms>/<same relative path>`;
   - writes each changed file to `<name>.laptrace-tmp` and renames it over the
     original;
   - reads every file back, checks it is the bytes intended and still
     round-trips, and decodes it to check the track, laps, AI count, mode and
     car are the ones picked.
2. `POST /api/evo/launch`: refuses if EVO is running or a game is connected
   to laptrace, then runs
   `systemd-run --user --collect --quiet --setenv=WAYLAND_DISPLAY=… --setenv=DISPLAY=… --setenv=DBUS_SESSION_BUS_ADDRESS=… --setenv=XDG_RUNTIME_DIR=… steam -applaunch 3058630`.
   Each variable comes from the server's own environment, else from
   `systemctl --user show-environment`. `systemd-run` puts Steam (if it has to
   start) in its own transient unit, so restarting laptrace.service does not
   kill it. Steam's launch options start the bridge, as before. No
   `-no_intro`: unchecked.
3. The page polls `/api/live` every 2 s: **Launched** (Steam asked, or EVO's
   process seen) → **Bridge connected** (`connected` and `game == "evo"`) →
   **In session** (`graphics.status == 2`, on track).

**Restore last backup** (`POST /api/evo/restore`) puts the newest backup's
files back (temp + rename), only while EVO is closed. That is the state
before the most recent pre-select.

`GET /api/evo/launch` returns the car list (with best valid lap and lap count
from laptrace's own EVO laps, matched by name), the track list per session
type, what the saves say now, whether each file is byte-exact, whether EVO is
running, and the backups.

### To check with the game running

1. Close EVO. In `#/evo`, pick the Ferrari, Race, Kyalami GP, 3 laps, 5 AI, and
   press Launch EVO. Does EVO start, and does the bridge connect?
2. In EVO: does the menu open on Instant Race (or at least does Instant Race
   show Kyalami, 3 laps, 5 AI), and is the Ferrari the current car? If EVO
   ignores or overwrites one of them on start, say which: that file is then
   dropped from the pre-select.
3. Press Start and drive a lap: does the step reach "In session"?
4. Pick Practice in `#/evo`, launch: does Practice open on Kyalami?
5. Close EVO, press Restore last backup, launch: are the previous choices back?
6. Pick a track in EVO itself for Practice (say Laguna Seca), close EVO, open
   `#/evo`: Laguna Seca should now be in the Practice track list (and in Race,
   marked "not yet picked").

## v0.2 as built

`crates/server/src/evocontent.rs` (package reader, tables, cache),
`evostats.rs` (car numbers), `evolaunch.rs` (catalog, weather, start time),
`tools/evo-content-fetch.py` (photos), `web/src/evomods.ts`. The launcher has
its own page, `#/evo/launch` (nav: Drive → Launch EVO); `#/evo` (Car → EVO
content) keeps the read-only content browser and mods. Each links to the other.
Checked on 2026-11-30 on a Linux PC (Proton) against build 25170311, read-only.

### content.kspkg, read-only

| Part | Build 25170311 |
| --- | --- |
| File table | the last **64 MiB** (0x4000000) of the file, 0x100-byte entries, 122,398 of them, then zero padding |
| Entry | path (0xE0 bytes), int32 (0), flags u16 (1 = folder, 0x100 = XORed), path length u16, a 64-bit path hash, size u64, offset u64 |
| Key | the last 8 bytes (`c135117da921979f`, i.e. 0x9F9721A97D1135C1 as in the notes): the table ends in zeros, and key ^ 0 = key |
| File bodies | XORed with the same key from their first byte when flag 0x100 is set |
| Path hash | no longer FNV-1a of the path as in the notes; not needed, entries are found by path |

The reader tries table sizes 32, 64, 128 and 256 MiB and takes the first whose
first entry is a valid path pointing inside the data, so a further move of the
table is found without a code change. It opens the package read-only, reads
the last 8 bytes, the table, and then a few small files by seeking. It never
writes, renames or locks it. A unit test builds a small package in the same
layout and checks the bytes on disk are unchanged after reading.

What it copies to `~/.local/share/laptrace/evo-content-cache/` (about 1 MB):

| From the package | What it gives |
| --- | --- |
| `system\tracks.table` | `TrackContentData` per track: name, nation, continent, folder, `is_release` |
| `system\track_containers.table` | `TrackContainersContentData` per event: track_name, layout_name, event_name, max_drivers, track_length, `is_instant_race`, `is_time_attack`, `test_stage`, `is_for_development` |
| `system\cars.table` | `CarContentData` per car: id, display name, brand, year, sub-categories (class), property_1 (road/race/track) |
| each car's `data\*.car` | `CarData.general.totalMass` (kg) |
| `uiresources\images\trackmaps\<track>-<layout>.svg` | the game's own layout map, one per layout (38) |

The tables are protobuf; their messages come from the descriptors embedded in
the exe (method in `docs/evo-setups.md`). A `.table` is `{ 2: { 3: [ { n: Row } ] } }`.
The cache is reused until the package's size or mtime or Steam's build id
changes; then it is extracted again (into `evo-content-cache.tmp`, then
renamed). If the package cannot be read, the old cache is kept if there is one,
and the page says why.

Since the follow-up the cache also holds the game's own pictures (track
photos, a thumbnail per car livery, the weather pictures), decoded from the
engine's textures: see "Game images" below. (v0.2 said there were no car
pictures in the package; there are, under each car's `generated\thumbnails`.)

### Every track and layout

Each released track (`is_release`, not `is_testing_disabled`) and each of its
events with `test_stage` >= 10 (LiveContent) and not for development gives one
`TrackItem`: Instant Race events for Race, Time Attack events for Practice.
That is 18 tracks, 36 race layouts and 37 practice layouts (the Nordschleife
Touristenfahrten is time attack only; Mullenbachschleife is at test stage 5 and
hidden, as in the game). The item is built as EVO writes it: nation (1), name
(2), layout (3), max_drivers (5), event_name (6), is_enabled = true (7),
continent (8), track_length (9), defaults left out.

**The byte-exact rule.** Items built from the tables are only written if every
track item in the saves (and in laptrace's backups of them) that the tables
also list is byte for byte the item built from the tables, and there is at
least one such item. The Kyalami GP items in the practice and race saves examined
are reproduced exactly (`tables_reproduce_the_saved_kyalami_items_byte_for_byte`,
on copies of the real files). Otherwise every table layout is still shown but
marked **Pick once in EVO**, and v0.1's rule applies (saved items, and the
other mode's item with the event renamed by EVO's pattern). The tables also
show why the pattern alone was not enough: COTA Club's race event is called
"Club Time Race", not "Club Race".

Track cards show a photo (when the fetch found one), the game's layout map,
nation, length, turns (from the web, single-layout tracks only), the driver limit, and tags: **In EVO
now**, **Driven** (laptrace has a lap there), **Pick once in EVO**.

### Every car

All 71 cars of `cars.table` are cards, plus any car in EVO's logs that the
table does not list (a mod). Class is the first of Formula, GT3, GT4, Cup, GT2,
Prototype, TCX from the sub-categories, else Race / Track / Road from
property_1. Sorted driven first, then by class in that order (race cars first),
then by name.

**Car GUIDs: still not derivable.** `guid_map.carhashguid` has 254 entries for
5 picked cars, keyed by a 64-bit hash. Tried, without a single match: FNV-1 and
FNV-1a, MD5, SHA-1 and SHA-256 (first 8 bytes, both byte orders) of 120,000
variants of every car path in the package (as is, lower case, `/`, file stem,
folder, car id). The Ferrari's and BMW's GUIDs (varint, little- and big-endian
u64, hex) appear nowhere in the package's non-texture files or in the exe, and
the garage file holds only the selected car. So a car's
GUID is only known once it is picked (guid_map already holds it, without a name;
see "Register all cars"). A car with no GUID in the logs and guid_map is shown
with **Pick once in EVO, then laptrace can select it**; a car with one can be
pre-selected as before.

### Car numbers

From laptrace's EVO player laps, matched by name: km driven (the #125
distance code), laps, sessions (15 min gap or a track change), best valid timed
lap per track and layout, last driven. From EVO's
`Results/*.sessionresults.json` (read-only): races, wins, podiums (top 3),
DNFs (no total time, or fewer laps than the leader). The player is the driver
whose name has no "•" (EVO marks AI with it); the date comes from the file name.
For a car with no EVO result files, laptrace's race log (`races`, EVO rows) is
used instead. Ideal and sim laps are not shown (not cheap per car).

### Weather and start time

| Field | Where | Values |
| --- | --- | --- |
| Weather | `LastGameMode.weather_type` (2), in `gamemode.lastgamemode` | `GameModeSelectionWeatherType`: 0 Clear, 1 Scattered clouds, 2 Broken clouds, 3 Overcast, 4 Drizzle, 5 Rain, 6 Heavy rain, 7 Custom, 8 Damp |
| Start time | `GameModeSelectionSession.time_of_day` (4) → `GameModeSelectionTimeOfDay` hour (4), minute (5), per session type | The saves examined: practice 10:45, race 15:00 (date 2014-08-15, time multiplier 1, left alone) |

`LastGameMode.weather_data` (3) holds one entry per weather type (EVO's own
values for each); laptrace only changes which one is picked. Clear (0) is
written by leaving the field out, as EVO does, so Clear → Rain → Clear gives
back the original bytes (tested). Custom is shown only when EVO already has
it. Same write safety as phase 2: byte-exact round trip of every file and
nested message, backup first, temp file and rename, read back and decode.
The results files carry `weather_type` and `hour`/`min` per session, which
will show whether EVO used the pick.

### Photos from the web (display only; now only a fallback, see "Game images")

`tools/evo-content-fetch.py`, run by hand, takes a free-licence photo per
track and car from Wikipedia / Wikimedia Commons (the article's lead image if it
is a photo, else its other Commons files; logos, flags and maps skipped),
resizes it to 640 px WebP into `web/public/evo/`, and records in
`web/public/evo/content.json` the article, the file page, author and licence of
each, plus a track's number of turns (from the infobox; shown only for tracks
EVO has one layout of, since it is the main layout's figure). Car power was
tried from infoboxes and dropped: 3 hits out of 71, one of them wrong. Track
photos skip PNGs (mostly circuit diagrams), statues, crashes, press boxes and
old-race shots. 8 cars have no photo (no free photo of that model found, or
only of another model); their cards show initials. The page credits each photo. Names,
classes, years, nations, lengths, driver limits and masses come from the game,
not from the web. Generic model pages mean some race cars show the road car.

### To check with the game running

1. Open `#/evo/launch`: 18 tracks with maps (and photos), 71 cars. Tracks not marked
   "Pick once in EVO" (the tables match the saves).
2. Close EVO. Pick Race, Monza GP (never picked in EVO), Rain, 13:30, 3 laps,
   5 AI, the Ferrari; Launch. Does Instant Race open on Monza with rain at
   13:30? If EVO ignores the weather or the time, say which: it is dropped.
3. Same for Practice on another never-picked layout (say Suzuka East).
4. Pick a car marked "Pick once in EVO" in EVO itself, close EVO: it should be
   selectable in `#/evo/launch` after a reload.
5. After a race, the car card's races / podiums count it.

## Game images (follow-up)

`crates/server/src/evoimages.rs`. The launcher shows EVO's own pictures: the
menu's photo of each layout on the track cards, the studio thumbnail of each
car (and of each livery) on the car cards and the car panel, and the weather
pictures in the weather picker. The Wikimedia photos (`web/public/evo/`) are
used only where the game has no picture (none today). Checked on 2026-11-30
on a Linux PC (Proton) against build 25170311, read-only.

### Where they are in content.kspkg

| Path | What | Count |
| --- | --- | --- |
| `uiresources\images\tracks\<track>-<layout>.texture` + `.texturemips` | menu photo per layout, same slug as the trackmap SVG | 39 (37 used: Mullenbachschleife is at test stage 5 and hidden; `nordschleife-btg` matches no released layout) |
| `content\cars\<id>\generated\thumbnails\<id>-<mech preset>-<visual preset>.texture` + `.texturemips` | studio thumbnail per mechanical + visual preset (livery) | 268 for 71 cars |
| `uiresources\images\weather\<name>.texture` + `.texturemips` | weather picture, 1200 x 400 | clear, scattered_clouds, broken_clouds, overcast, drizzle, rain, heavy_rain, custom (+ cloudy, sunny, unused). Damp has none |

Also there, unused: `uiresources\images\showrooms` (23), `specialevents`
(42), `buttontiles` (37). `.texturemips` files are stored without the XOR
(flag 0), the `.texture` headers with it.

### The .texture header

Protobuf, no schema in the exe needed. Seen in every file:

| Field | Meaning | Kyalami GP | BMW M4 GT3 thumbnail |
| --- | --- | --- | --- |
| 1 | width | 3840 | 1024 |
| 2 | height | 2160 | 1024 |
| 3 | mip count | 12 | 1 |
| 4 | pixel format | 34 (BC7) | 34 |
| 6 | always 1 | | |
| 10 | source: 1 the artist's PNG path (`X:\uiresources\images\tracks\kyalami-gp.png`), 2 width, 3 height, then import settings | | none |
| 12 | tiling: 1 tile width px (256), 2 tile height px (256), 3 (1), 4 first tile of each mip (packed: 0, 135, 175, 187, 191, 192…198), 5 tiles in each mip (packed: 135, 40, 12, 4, 1 × 8), 7 one value per tile (1024 each, meaning unknown) | | 0 / 16 tiles |
| 13 | always 1 | | |

Formats seen: **34** (BC7; nearly all), **33** (only Fuji GP; decodes as BC7,
probably the sRGB flavour), **3** (plain RGBA8, 512 x 512, one mip, no field
10 or 12, transparent around the car: 12 car thumbnails such as the Porsche
992 GT3 Cup's). Anything else is skipped and the web photo (or initials) shown.

### The pixels (.texturemips)

BC7 blocks (16 bytes per 4 x 4 pixels) in 64 KiB tiles of 256 x 256 pixels:
64 x 64 blocks row-major inside a tile, tiles row-major across the mip, every
mip starting on a new tile at `first tile × 65536`, largest mip first. So
Kyalami's 13,041,664 bytes are exactly 199 tiles. RGBA8 files are the mips one
after the other, 4 bytes per pixel. Checked by decoding a track, a car and a
weather picture and looking at them.

### What is extracted, and how long it takes

During the existing extract step (same cache, same invalidation: package size,
mtime, Steam build id; the cache version went to 2 so an old cache is
re-extracted once), only what the launcher shows:

- each released layout's photo: the smallest mip at least 960 px wide (mip 2
  of a 3840 x 2160 picture: 12 of its 199 tiles are read), as a 960 px JPEG,
  `evo-content-cache/images/tracks/<slug>.jpg`;
- every car thumbnail (1024 x 1024, one mip, 1 MB each): the default livery
  as a 640 px JPEG in `images/cars/<id>.jpg`, and, when the car has more than
  one, each livery as a 320 px JPEG in `images/liveries/<id>~<visual>.jpg`
  (`<id>~<mech>~<visual>.jpg` past the first mechanical preset).
  The default is the lowest mechanical preset, then the lowest visual preset
  (`cars.table` names no default livery; numbers are compared as numbers, so
  `visual_2` comes before `visual_10`, and `visual_99` last);
- the 8 weather pictures, 400 px JPEGs in `images/weather/`.

Transparent pixels are laid over the BC7 thumbnails' own studio grey
(44, 44, 42). Decoding is pure Rust (`texture2ddecoder` for BC7,
`jpeg-encoder`), so the build needs nothing new on the PC. Only the chosen mip's
tiles are read (seek + read, as for the tables); the package is never read
whole. On the PC tested: 37 tracks, 71 cars, 256 liveries, 8 weather pictures, about 8
MB, in **3.3 s** (cars spread over up to 8 threads; 10.9 s single-threaded).
That time is paid once, on the first `/api/evo/launch` after a game update.
The server log line says what was decoded and names anything that was not.

`GET /api/evo/image/<tracks|cars|liveries|weather>/<file>.jpg` serves them
from the cache (names checked: letters, digits, `_`, `-`, `~`). In
`/api/evo/launch`, a track has `image`, a car `image` and `liveries` (`name`
= the visual preset's number, `image`), and the status `weather_images`
(same index as `weather_names`, null for Damp).

**Not committed.** The pictures are Kunos's; they stay in the local cache and
are never written to the repo. The only test file is the 534-byte header of
`kyalami-gp.texture` (`crates/server/testdata/evo/kyalami-gp.texture`); the
decode test fills its mip 2 with synthetic BC7 blocks.

### On the page

- Track cards: the game's photo, with the layout map in the corner as before.
- Car cards: the game's thumbnail of the default livery.
- Car panel: the thumbnail, and, for a car with more than one livery, every
  livery by version. A click picks it (see "Liveries" below).
- Weather: tiles with the game's picture and name instead of a drop-down
  (the drop-down comes back if the cache has no weather pictures). Custom is
  offered only when EVO already has it, as before.
- Credits for a Wikimedia photo are shown only where that photo is used.

### Still to check in the game

1. Open `#/evo/launch`: every track card and car card shows a picture from
   the game (no initials), and the weather row shows the game's pictures.
2. Click the Alfa Romeo Giulia GTAm: 9 liveries; clicking one picks it.
3. After the next EVO update, the first load of `#/evo/launch` takes a few
   seconds longer (re-extraction), and the log line names anything not decoded.


## Auto-start

First real launch (2026-11-30): the pre-selected track was honoured, but EVO
opened on its main menu and the player still had to press **Drive**, then
**Start**. EVO has no command line for that and its menu (cohtml) is in the
encrypted package, so laptrace presses the keys itself, carefully.
Code: `crates/server/src/evoauto.rs` (log, steps, the run, HTTP),
`crates/server/src/evoinput.rs` (uinput keyboard, input watch, KWin),
`web/src/evoauto.ts`.

### What happens after Launch EVO

The log watch runs after **every** launch; keys are sent only with
**Auto-start** ticked (off by default, kept in the settings table as
`evo_autostart`).

1. **Wait for the menu.** laptrace tails the newest
   `Saved Games/ACE/Logs/log-*.txt` changed since the launch (read-only) until
   `[gameface] [info] UIGameModeEvent [object Object] goto menu.html,main/main`
   (about 30 s after start on the PC tested). Gives up after `menu_timeout_s` (300 s).
   `goto_origin menu.html,main/main` (back from a session) does not count.
2. **Settle** `settle_ms` (3 s; at least 1 s so KWin has taken the new virtual
   keyboard). In the real log EVO arms its menu input 2.4 s after the menu line.
3. **Arm**: a uinput virtual keyboard named `laptrace EVO auto-start` (only the
   keys in the steps) and a watch on every readable
   `/dev/input/by-id/*-event-{joystick,kbd,mouse}`.
4. **Steps**, in order. Each is a key or a wait for a page, with a pause before
   it. Before every key laptrace asks KWin for the active window and stops
   unless it is EVO's (resource class `steam_app_3058630`, the exe name, or a
   caption with "Assetto Corsa EVO"), then checks everything below once more
   and sends press + release (80 ms).
5. **Wait for the session**: `Request session start` / `Game Started!` /
   a track scene loading. Then the strip shows **In session**.

It stops at once, sending nothing more, when:

- a wheel button is pressed or a wheel axis moves more than 8% of its range
  (pedals, steering), or a key/mouse button is pressed on a watched device;
- EVO's log shows a session starting (the player pressed Start);
- laptrace sees a live session: bridge sending EVO data with graphics status
  live, or the car above 2 km/h. (EVO's session type is not used: 0 means
  time attack, and what it reads in the menu is not verified);
- EVO left its main menu during the settle delay;
- a wait step's page does not open in time (`timeout_ms`, 15 s): the steps need
  tuning;
- `timeout_s` (60 s) passed since the menu, or **Stop** was pressed.

The virtual keyboard and the watch are dropped as soon as the steps end.

### The steps (needs tuning)

Default, a guess: `enter` (Drive, if it has the focus when the menu opens) →
wait for `singleplayer.html` (the page Drive opens; in the real log 11 s after
the menu, when the player pressed it) → 2.5 s → `enter` (Start). Edit them on
`#/evo/launch` under *Auto-start steps → Edit steps*, as JSON:

```json
{
  "settle_ms": 3000, "menu_timeout_s": 300, "timeout_s": 60, "tuned": false,
  "steps": [
    { "key": "enter", "note": "Drive" },
    { "wait": "singleplayer.html", "timeout_ms": 15000, "note": "Drive's page opens" },
    { "key": "enter", "delay_ms": 2500, "note": "Start" }
  ]
}
```

Keys: enter, esc, space, tab, backspace, up, down, left, right, pageup,
pagedown, home, end, a-z, 0-9, f1-f12. Set `"tuned": true` once it works; the
"needs tuning" tag goes away. **Test sequence** runs the steps now, only with
EVO running and its log on the main menu, and gives 5 s to switch to EVO
first (or press it from the phone, so EVO keeps the focus).

### What EVO actually used

Whether or not auto-start is on, the run reads the session-start line, e.g.

```
Game Started! GameModeType_PRACTICE | Laguna Seca GP Time Attack Practice  600 seconds @2014/8/15 10:45:0 | ks_mazda_mx5_nd_cup | GameModeSelectionWeatherType_CLEAR | 0 opponents | AssistPresetListType_CUSTOM
```

plus the last `onSetPlayerCurrentCarCommand: Set new car <guid> …` before it
and the track scene (`Loading started: content\tracks\laguna_seca\…`), and
checks them against EVO's saves at launch (session type, track + layout, car
GUID, weather, start time). The page shows "EVO used: …" and a line per value
that was not honoured; the server log has the same (`evo: …`). In the
2026-11-30 log the menu opened on the pre-selected Ferrari 296 GT3 and the
player then picked the Mazda MX-5 Cup by hand: a car changed by hand shows as a
mismatch, which is right.

### Desktop access on the game PC (checked 2026-11-30, KDE Plasma 6 Wayland, KWin 6.8.1)

- **uinput**: `/dev/uinput` is `crw-rw----+ root root` with the seat ACL
  `user:<you>:rw-`, so the user service can open it. Checked by making the
  device and destroying it without sending a key
  (`cargo test -p laptrace-server rig_ -- --ignored`). If it ever stops
  working (another seat, a different login), the run stops with "cannot open
  /dev/uinput"; the fix is a udev rule, for you to add by hand:
  `/etc/udev/rules.d/60-uinput.rules`:
  `KERNEL=="uinput", SUBSYSTEM=="misc", TAG+="uaccess", OPTIONS+="static_node=uinput"`,
  then `sudo udevadm control --reload && sudo udevadm trigger`.
- **Active window**: KWin has no D-Bus getter for it. laptrace writes a
  two-line script to the temp folder, loads it with
  `gdbus call --session --dest org.kde.KWin --object-path /Scripting --method org.kde.kwin.Scripting.loadScript <file> <name>`,
  runs `/Scripting/Script<id>` `org.kde.kwin.Script.run`, reads the line it
  `print`s (a unique token + the window as JSON) from
  `journalctl --user -t kwin_wayland`, and unloads it. About 0.3-0.7 s per
  check. (`org.freedesktop.ScreenSaver.GetSessionIdleTime`, which would show
  any keyboard/mouse input, answers "not supported" on this Plasma.)
- **Real input**: the wheel (`*-event-joystick`) is readable through the seat's
  uaccess ACL, as for push-to-talk. The keyboard and mouse
  (for example `usb-<vendor>_<keyboard>-event-kbd`, and a mouse's `-event-kbd` and
  `-event-mouse`) were **not** readable by the user on the PC tested, so keyboard
  and mouse input does not stop the run there; the page says which devices are
  not watched. The active-window check before every key still stops it if you
  switch window. To have the keyboard watched too, you can add (by hand) a rule
  that gives keyboards uaccess, which also lets any program you run read them:
  `/etc/udev/rules.d/61-laptrace-kbd.rules`:
  `SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_KEYBOARD}=="1", TAG+="uaccess"`.
  laptrace changes no system configuration itself.

### HTTP

| Method | Path | What |
| --- | --- | --- |
| GET | `/api/evo/autostart` | `{config, progress, keys, defaults}`; `progress` is the latest run |
| PUT | `/api/evo/autostart` | save the config (checked: 1-20 steps, known keys, limits) |
| POST | `/api/evo/autostart/test` | run the steps now (409 unless EVO is running and on its main menu) |
| POST | `/api/evo/autostart/stop` | stop the run |

`progress.stage` is `launched` → `menu` → `keys` → `session`; `stopped` says
why it ended early; `used` and `checks` say what EVO used.

### To check with the game running

1. Tick **Auto-start**, Launch EVO, keep hands off the wheel: the strip goes
   Launched → Menu → Auto-start → In session. If it stops at "EVO did not open
   singleplayer.html", Enter does not press Drive: find the keys (arrows?) that
   reach Drive from the menu's first focus and edit the steps; same for Start.
   Then set `"tuned": true`.
2. Touch the wheel during the 3 s settle: it stops ("You touched …"), no key sent.
3. Alt-tab away from EVO before the first key: it stops ("EVO is not the
   active window (…)"). Confirm the class it reports for EVO itself is
   `steam_app_3058630` (or adjust `is_evo` in evoinput.rs).
4. Check the bridge in EVO's menu does not already report a live session
   (graphics status 2); if it does, auto-start always stops with "laptrace sees
   a live session" and the live check needs changing.
5. After the session starts, "EVO used: …" matches the pick; no mismatch lines.

## Register all cars

`crates/server/src/registercars.rs`, `web/src/registercars.ts`, on `#/evo`. An
unattended run that picks every car laptrace has no GUID for, once, in EVO's
car list. It writes nothing into EVO's files.

**What counts as registered.** `garage.drivergarage` holds one GUID, the car
picked now, and no name, so it cannot list the missing cars by itself. The rule
is the launcher's: EVO's log (`Set new car <GUID> content\cars\<id>\...`) or an
earlier run gave the car a GUID, and `guid_map.carhashguid` lists it. (guid_map
was last written a day before the MX-5 was first picked and has its GUID, with
254 entries, as many as the car models EVO's list returns: EVO makes the GUIDs up
front, and a pick only shows which is whose.) Cars the run registers are kept in
the settings table (`evo_register_state`), so deleting EVO's logs does not lose them.

**What the log shows when a car is picked by hand** (2026-11-29 and -30, three picks):

| Log line | When |
| --- | --- |
| `getAllCars All all`, `Returning 71 models`, `Selected <car now> preset_...` | the car list opens from the single-player page |
| `getAllCars Mazda mazda`, `populateCars 3` | a brand is chosen |
| `Selected Mazda MX-5 ND Cup preset_mx5ndcup_mech_1 ...` | a car is opened (not picked yet) |
| `onSetPlayerCurrentCarCommand: Set new car <GUID> content\cars\ks_mazda_mx5_nd_cup\...` | it is picked; the garage save was written 0.1 s earlier |
| `[VehicleSystem][<GUID>][false] Load Completed` | it has loaded (1.3 s later) |

Names in `Selected` lines are the content table's, and all 71 differ, so the run
knows which car EVO opened *before* the key that picks it.

**Per car**: the arrow keys to its place in the list; the key that opens it; check
`Selected` is this car; the key that picks it; then check `Set new car` has this
car's id, no other car has that GUID, guid_map lists it, and the garage save
selects it; keep it; wait for `Load Completed`. Before every key: KWin's active
window, the wheel watch, no session, no Stop. It stops on anything else than
expected, on 90 s for one car, or on 90 min for the run (as set). Start again goes
on from the first car still missing, from EVO's main menu.

**Order of EVO's list**: not known; laptrace guesses brand, then name. When EVO
opens another car than expected, the run stops with nothing picked and remembers
which car is at that place, so the next Start uses the corrected order. If one
car opens for two places, the arrows are wrong and the places are forgotten; they
are also forgotten when steps, columns, from or order change. `"order"` takes the
whole list by hand.

**Settings** (`evo_register`, edited as JSON under *Edit steps*): `open` (main menu
to the single-player page) and `car` (one car), with the steps `{key, times}`,
`{wait: page}`, `{log: text}` (since the last key), `{goto: true}`, `{check: true}`,
each with `delay_ms`, `timeout_ms` and `note`; `columns` (5, a guess), `from`
(`first`: the list opens on its first car; `current`: on the car picked now),
`settle_ms`, `press_ms`, `between_ms`, `car_timeout_s`, `timeout_s`, `order`, `tuned`.
The `check` step may be removed (say, if EVO's log turns out to be written in
blocks and comes too late): the save check after the pick stays.

| Method | Path | What |
| --- | --- | --- |
| GET | `/api/evo/register` | config, defaults, cars with `registered`, progress (`?progress=1`: progress only) |
| PUT | `/api/evo/register` | save the config (409 while a run goes) |
| GET | `/api/evo/register/dry` | the key sequence as text; nothing is sent |
| POST | `/api/evo/register/start` | `{limit?}` cars; 409 unless EVO is on its main menu and auto-start is not sending keys |
| POST | `/api/evo/register/stop` | stop the run |

### To check with the game running

1. In EVO, with the keyboard only: main menu, Drive, the car tile, the car list, one
   car, pick it. Note the keys, how many cars per row, where the focus is when the
   list opens, and the order. Put them in *Edit steps*, then read the dry run.
2. EVO on its main menu, **Try one car** (best from the phone). It should end with
   "1 of 1 done" and the car selectable on `#/evo/launch`. If it stops at "did not
   show in EVO's log", look whether the log lines come late.
3. Touch the wheel, and alt-tab, during a run: both stop it with no further key.
4. **Start**, hands off. Afterwards the car EVO has selected is the last one
   registered; the launcher sets it again on the next launch.

## After an EVO update

`evoguard.rs` reads Steam's `buildid` (`appmanifest_3058630.acf`, read-only).
The save writers were made on build **25170311**, which is verified from the
start. On any other build `/api/evo/prepare` and `/api/evo/restore` refuse until
every check passes; the build is then kept in the settings table
(`evo_verified_builds`) and never checked again unless asked ("Check now" on
#/evo). The checks run by themselves when a launcher page or #/evo is opened.

| Check | Passes when |
| --- | --- |
| Practice, Race, Last session, Garage save | parses and re-encodes byte for byte; changing every value the launcher changes and changing it back gives the same bytes |
| Content package, Content tables | the package opens on this build and its tables re-encode byte for byte |
| Track data | `TrackItem`s built from the tables are the saved ones byte for byte |
| Save layout in the game | the `FileDescriptorProto`s in the new exe have every field and enum value the writers use, same number, name and type, and `TrackItem` has no new field |

The last one matters because the saves on disk may still be the old build's, and
those would pass after any update. If EVO changed a track's own data (length,
event name), Track data fails until EVO has saved a session on the new build:
launch without changes, start a session, check again. For the same reason,
track items are no longer read from backups older than the installed build.

Also blocked: a Steam update waiting or under way (`StateFlags`; Steam would
finish it on launch, after the write), an unreadable build number, and a new
build while EVO is running. A failed "Check now" on a verified build is shown
but does not undo it.

`cargo test --release -p laptrace-server real_game -- --ignored --nocapture` on
the game PC runs the checks on the installed game, writing nothing to it.

## Session options

`crates/server/src/evoopts.rs`, `web/src/evoopts.ts`: more rows in the Drive
panel, sent with the rest of the pick to `/api/evo/prepare` and written with the
same backup, temp-and-rename, read-back and update-guard rules.
`GET /api/evo/options` returns what the saves say now.

Found on 2026-12-01 (build 25170311) by decoding the saves with the exe's
descriptors (`GameModeSelectionSession`, `RacingSettingsAssistPreset`,
`AssistPresetSave`) and diffing them against laptrace's backups:

| Option | File | Field |
| --- | --- | --- |
| Length (sessions set in time; practice) | `GameModes/*.gamemodesave` | `sessions[0].duration` (2), seconds, when `duration_type` (3) = 1. Practice was 180 in the backups and 600 after the player set 10 min |
| AI strength | `GameModeType_INSTANT_RACE.gamemodesave` | `min_strength` (30), `max_strength` (31): 88 and 93. laptrace takes 50-100 (EVO's own slider limits are in no file) |
| AI driving | same | `aggressivness` (32), `AiDriverData.AggressivnessCategory`: Safe 1, Normal 5, Competitive 10 |
| Assists (10 on/off) | `AssistSettings/AssistPresetListType_CUSTOM.racingsettingsassistpreset` and `AssistSettings/current.assistpresetsave` | each a `RacingSetting` (off 0, on 1, free 2). `current` wraps the preset in use; both are written, and only while it is byte for byte the custom one |

Not offered, and what would let laptrace find them:

- **Fuel, tyres, setup.** In `CarSetupData` (`fuel_strategy`, `TyreAlignment.compound`),
  and there is no saved setup anywhere under `Saved Games/ACE`; no session save
  has them. Save a setup in EVO's garage once.
- **Damage, stability control.** `RacingSettingsAssistPreset.damage_rate` (14) and
  `stability_control` (5, with min/max 16/17) are floats the file examined had never
  written, so their scale (0-1 or 0-100) is unknown. Change each once in EVO's
  custom assists.
- **Grid slot.** `starting_position` (22) is 5 with 9 AI; whether it counts from 0
  or 1 is not known.

The update guard checks the new fields in the exe (including the nested
`AiDriverData.AggressivnessCategory` values) and adds an "Assist settings save"
check: every assist turned over and back gives the same bytes in both files.
Missing assist files pass that check (nothing is written then).

### To check with the game running

1. Race: set AI strength 75 to 80 and AI driving Competitive, launch. Does EVO's
   race menu show them?
2. Turn on Automatic gearbox and Racing line, launch. Are they on in EVO's assists
   (Custom preset), and in the car?
3. Practice: set Length 25, launch. Does practice show 25 minutes?


## Liveries

`crates/server/src/evolivery.rs`, `web/src/evolivery.ts`. Checked on 2026-12-01
on a Linux PC (Proton), build 25170311, read-only.

**The livery is in the garage save.** `DriverGarageData.selected_car_pguid` is
not one GUID per car but one per car + mechanical preset (version) + visual
preset (livery). `guid_map.carhashguid` holds 254 of them for 71 cars, all made
on the first launch. The GUIDs are random per profile, but the keys are not:

```
key = FNV-1a 64 of  <actor path><mechanical preset path><visual preset path>1
```

nothing between the parts, then the character `1`, UTF-8, spelled as in the
car's `content\cars\<id>\presets\*.carfinalstate` (`CarFinalStateData`: 2
actor; `body` 10: 1 mechanical, 2 visual). Found in the game's own lookup (it
joins three strings, appends `1`, hashes, and makes a GUID when there is none).
All 254 keys of the real map are matched, and the 5 GUIDs in EVO's logs come
out as the right cars. Only the Golf R's liveries 10 and 11 have no GUID yet.

So the earlier note that a car must be picked once in EVO no longer holds: all
71 cars have a GUID, and a car never driven is offered on its first livery.

- The rows (paths, the presets' own names, race number) are read in the extract
  step into `evo-content-cache/liveries.json`; the cache version went to 3.
- `/api/evo/launch`: each livery has `label`, `version` (when the car has
  several), `number` and `guid`. A car's `guid` is the livery EVO is on, else
  the last one in EVO's logs, else the first.
- The page sends the livery's GUID as `car`. `prepare` did not change: it writes
  the GUID into the garage (backup, byte-exact, read back), behind the update guard.
- **Trust.** If no key matches, or a GUID in EVO's logs turns out to be another
  car, no livery gets a GUID: they are display only and a car needs a GUID from
  the logs, as before. The guard's "Car liveries" line says which. A changed key
  rule does not block the other saves.
- A livery edited in EVO's own customisation is stored elsewhere (`sandbox_cars`,
  empty here) and is not offered.

### Still to check in the game

1. In Launch EVO pick the Ferrari 296 GT3, livery "296 GT3 Plain", and launch.
   Is the car in EVO the plain one (on the menu and on track)?
2. Pick a car never driven (for example the Porsche 911 GT3 Cup, "No ABS No TC"):
   does EVO open on it, in that version?

## Phase 3 as built

`crates/server/src/evomodmgr.rs`, `web/src/evomodmgr.ts`, the **Mods** box on
`#/evo`. Where EVO reads mods: the exe (build 25170311) has the strings `mods`,
`.kspkg`, `ExternalLiveries` and `ModdedCarContentData`, and EVO 0.9.1's install
guides (simracingcockpit.gg, evoforge.fr) both say a car mod is one `.kspkg`,
usually in a zip, put directly in `Saved Games/ACE/mods`. Neither folder existed
on the PC inspected, so no log line about mods has been seen.

| Request | Does |
| --- | --- |
| `GET /api/evo/mods` | the list, and `blocked`: why nothing may change now |
| `POST /api/evo/mods/upload?upload=<hex>&path=<rel>` | one file, raw body |
| `POST /api/evo/mods/install {upload, name}` or `{url}` | unpack, store, turn on |
| `POST /api/evo/mods/set {id, on}` | on or off |
| `POST /api/evo/mods/remove {id}`, `/put-back {id}` | remove with a backup, undo |

- **Folders.** Beside the database: `evo-mods/<id>/` (`meta.json`, and `files/`
  while the mod is off), `evo-mods-removed/<unix ms>-<id>/`,
  `evo-mods-uploads/`. `LAPTRACE_EVO_SAVED` points the game side at a scratch
  copy. The game and the store are on different disks, so files are copied,
  synced, checked by sha256, then the source is deleted.
- **What is installed.** `.kspkg` at any depth goes directly into `mods/`;
  `uiresources/…` goes to `mods/uiresources/…`; a livery (an `ExternalLiveries`
  folder, or JSON with replacement texture paths) goes to `ExternalLiveries/`.
  The rest (readme, pictures) is left out, programs always. `.zip`, `.7z` and
  `.rar` are told by their contents and unpacked by `bsdtar` (20 GB limit).
- **Refused.** Tracks (loose folders, `.scene`), `content.kspkg`, `.kn5` mods,
  links, names EVO cannot use, two packages of the same name in one download.
- **By hand.** Anything else in the two folders is listed, never changed; track
  folders (EvoForge's) are marked as tracks. `content/tracks` and `mods` beside
  the game are looked at too. EvoForge's changes inside `content.kspkg` cannot
  be seen. A track packed as `.kspkg` cannot be told from a car.
- **Conflicts.** Paths compare without case, as in Wine. A mod that clashes with
  one that is on, or with a file added by hand, is stored but stays off.
- **When.** Not while EVO runs, nor while Steam has an update waiting or under
  way (or its manifest cannot be read); checked again after copying. A build
  whose *saves* are not verified does not block: a mod that breaks on a new
  build must still be possible to turn off.
- **Backups of removed mods are kept** until deleted by hand.

## Build 27201243 (EVO 0.10, 9 Dec 2026)

Found by the update guard on the day it shipped: four checks failed.

- **Content package.** The file table is still 64 MiB, but the package has
  151,838 entries now, so 32 MiB from the end is a real entry in the middle of
  the table, and the reader took the last 20,766 entries for the whole table
  (`system\tracks.table not in the package`). A size is now the table's start
  only when the 0x100 bytes before it are not an entry too.
- **`TrackItem.is_rolling_start_allowed` (11, bool)**, new. Not in any table
  under that name; laptrace sets it when the layout has a `rolling_start` in
  the new `system\track_layouts.table` (`TrackLayoutsContentData`, row field
  31: track_name 1, layout_name 2, is_polesitter_on_left 10, rolling_start 11).
  35 of 41 layouts have one; the Nordschleife-only Oldtimer, Mullenbachschleife,
  Touristenfahrten, Vallelunga and the test layout do not. **Unconfirmed until
  EVO writes a save on this build.** Saves from before the update have no
  field 11 and match the new tables byte for byte otherwise, so Track data
  accepts a saved item equal to the built one without field 11
  (`before_rolling`); any other difference still fails. The cost: a 0.10
  save that leaves field 11 out where laptrace sets it would pass too, so
  the rule stays unconfirmed until a 0.10 save is compared by hand (field 11
  in the new save against the layout).
- **Content:** 77 cars (6 new road cars: Ferrari Purosangue, Lamborghini
  Temerario, Mercedes-AMG A45 S, G 63 and GT 63, Morgan Super 3; they need a
  GUID like any car, see "Register all cars"), 22 tracks (new: **Eifel**, the
  free-roam map, one `Freeroam` container with `is_cruise`, test stage 1, so not
  offered for Practice or Race), a `<layout> Hotlap` event per layout
  (`TrackContainersContentData.is_hotlap`, 23, new), the 30 Academy events gone,
  Watkins Glen's "GP Hotstint" now "GP Inner Loop Hotstint".
- **`GameModeType_FREEROAM_HOTLAP` = 13**, new.
- **Free roam** keeps its options in `GameModes/free_roam.freeroamoptions`
  (`FreeRoamOptions`: time_of_day 1, weather_preset 2, experience 7 Easy 0 /
  Realistic 1, show_navigation_line 11, starting_spawn_group_guid 13 (fixed64),
  show_navigation_turns 14, traffic_quantity 16 Off 0 / Low 1 / Medium 2 /
  High 3, enable_traffic_collisions 17, traffic_mode 18 Standard 0 / Realistic 1,
  version 100 = 2). Spawn points are `system\freeroam_spawns.table`
  (`FreeRoamSpawnsData`: guid, name, poi_type, is_enabled, is_default, spawns_wp,
  poi_transform). Written by the launcher since the next section.

## Free roam (EVO 0.10)

`crates/server/src/evofreeroam.rs`, `web/src/evofreeroam.ts`. **Free roam** is a
session type in the Drive panel (after Race weekend). It is greyed with "Open
Free roam once in EVO" until EVO has written `free_roam.freeroamoptions`.

Picked there, and written into that file (byte-exact, backup, temp and rename,
read-back, the update guard, like every other mode): **Start at** (a spawn
group: the 13 enabled `ParkingLot` rows of `freeroam_spawns.table`, Adenau and
Touristenfahrten marked default by EVO; "As in EVO" leaves field 13 out),
**Traffic** (Off/Low/Medium/High), **Drivers** (traffic mode Standard/Realistic),
**Collisions** with traffic, **Experience** (Easy/Realistic), **Navigation**
line, plus the panel's own **Weather** (`weather_preset.type`) and **Start
time** (`time_of_day` hour/minute). The car goes to the garage save and the
assists to their files as for other modes. No track (always Eifel) and no
`LastGameMode`: EVO did not write it when free roam was started from its menu.

Launch sends `{"auto_keys": false}` to `/api/evo/launch`: auto-start's key
steps are for Practice and Race, so a free roam launch is only watched, and
the panel says to pick Free roam in EVO's menu.

The update guard has a "Free roam save" check (every option changed and back
gives the same bytes; a missing file passes) and checks `FreeRoamOptions`,
`GameModeWeatherData.type`, `FreeRoamSpawnsData` and the three enums in the exe.

### To check with the game running

1. Pick Free roam, Start at Barweiler, Traffic High, Realistic drivers,
   Weather rain, 07:30; launch; pick Free roam in EVO. Does EVO's free roam
   menu show those, and does the car start at Barweiler? (Confirms that
   `starting_spawn_group_guid` takes a `FreeRoamSpawnsData.guid`.)
2. Does EVO write `gamemode.lastgamemode` when leaving free roam? If it does,
   laptrace could set type 5 too, and auto-start could get free roam steps.

### Free roam map

The start point is picked on a map of the Eifel rather than in a list: the 13
towns at their `poi_transform` positions, the selected one
filled, EVO's two defaults dashed, and the other named places of
`freeroam_spawns.table` (landmarks, garages, fuel stations, food, hotels,
statues; "Dev …" rows left out) as small dots for orientation. "As in EVO"
leaves the start to EVO. Traffic, drivers, collisions, experience and the
navigation line are button groups, like the session picker.

Under the markers is EVO's own world map (evoworld.rs, cache version 6), the
one its pause menu shows: `content\tracks\eifel\generated\chart\
{background,roads}_<level>_<x>_<y>.texture`, levels 0 to 6, 1024 x 1024 with
one mip. Terrain (`background_*`) is BC1 (format 13, 8 bytes a block), roads
(`roads_*`) BC3 (format 17) with alpha; both use the same 64 KiB tiling as the
BC7 pictures. Level 4 is 6 x 6 tiles (x and y from -3 to 2), 8192 m each:
tile (x, y) covers world x from `x * 8192` and z from `y * 8192`, z growing
*down* the picture. That was fitted, not read: scored over tile sizes and the
four axis flips, only 8192 m with no flip puts the 13 spawn points on the
built-up (purple) pixels, and the Nordschleife and GP circuit land where the
cached track maps put them. The server composes roads over terrain, crops to
the land (the sea colour is the top-left tile's corner), scales to 4096 px
wide and keeps `images/freeroam/map.jpg` (about 850 KB) with the world
coordinates of its corners in `freeroam/world.json`.

The same file has the free roam key art (`uiresources\images\tracks\
eifel-freeroam`, 1920 px), the timed roads from
`system\gamemodes\free_roam.timeattackelements.json` and
`free_roam.atobelements.json` (start, way points and finish of each; the two
files list the same four roads, "TestMesh" left out) and the welcome tips of
`uiresources\localization\freeroam\welcome.en.loc`. `/api/evo/freeroam/world`
serves it.

### Free roam page

`#/evo/freeroam` is free roam on its own page: the key art as a hero, the big
map (drag to pan, wheel or buttons to zoom, layer chips for the routes and
each kind of place) beside the Drive panel, a card per timed road with its
nearest start town ("Start in Adenau" picks that town and zooms to the road),
the car grid and EVO's tips. The Drive panel of `#/evo/launch` shows the same
map, smaller, when Free roam is the session, with a link to the page.
