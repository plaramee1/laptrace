# laptrace on Linux

The games run under Steam's Proton. laptrace's server runs natively; only the
small bridge runs inside the game's Proton (Wine) session, where the game's
shared memory lives, and forwards it to the server over UDP (port 8421 on
localhost).

Below, `<steamapps>` is the `steamapps` folder of the Steam library that holds
the game (by default `~/.local/share/Steam/steamapps`; a second library on
another drive has its own), and `<laptrace>` is the install folder
(`~/laptrace` by default).

## Install and update: deploy/deploy.sh

Run it from a clean checkout of what you want to install:

```sh
deploy/deploy.sh --dry-run   # commits, files and restarts it would bring; changes nothing
deploy/deploy.sh             # build HEAD, install, restart laptrace.service
deploy/deploy.sh --host gamepc   # the same, on another PC over ssh
```

It ships `git archive HEAD` (uncommitted work is not installed) into
`<laptrace>`, builds the server, the bridge (windows-gnu) and the web, installs
the bridge exe into the AC prefix's `drive_c/laptrace` and the CSP app into
AC's `apps/lua/laptrace` through a temp file + `mv` (never `cp` over a running
exe), installs the systemd user units in `deploy/`, restarts
`laptrace.service`, and prints what changed. It refuses while a game is running
(building beside a game can freeze a PC; `--even-if-game` overrides — see
[the health log](guide/settings-and-system.md#pc-health-log)).

Settings come from the environment or `deploy/deploy.env` (not in git; copy
[deploy/deploy.env.example](../deploy/deploy.env.example)):

| Setting | Default | What |
|---|---|---|
| `LAPTRACE_DEPLOY_HOST` | empty: this PC | ssh host of the PC running the game |
| `LAPTRACE_DIR` | `$HOME/laptrace` | install folder |
| `LAPTRACE_STEAM_LIBRARY` | `$HOME/.local/share/Steam/steamapps` | the `steamapps` folder holding AC and EVO |
| `PITWALL_OUTPUT` | `DP-4` | KDE Plasma output for the pit wall window |

Needs: Rust via rustup with the `x86_64-pc-windows-gnu` target and MinGW-w64
(`x86_64-w64-mingw32-gcc`), Node.js 20+, `rsync`, systemd user services, and
`uv` for the voice's Python venv.

### What gets installed

| Unit | What |
|---|---|
| `laptrace.service` | the server: HTTP and WebSocket on :8420, UDP 127.0.0.1:8421 |
| `laptrace-backup.timer` | nightly database backup at 04:30 ([backup.md](backup.md)) |
| `laptrace-voice.service` | the race-engineer voice: Kokoro-82M TTS and faster-whisper push-to-talk on a local GPU (first install downloads ~3 GB) |
| `laptrace-pitwall.service` | opens the pit wall page on a chosen monitor when the game connects (KDE Plasma: a KWin window rule, merged into `~/.config/kwinrulesrc` after a backup) |

Audio (the engineer's voice, push-to-talk) goes through PipeWire. The EVO
auto-start keys use `/dev/uinput` ([evo-launcher.md](evo-launcher.md)).

### Version banner

The running bridge and in-game app only reload when Content Manager / AC
restart. Until they do, the pages show a banner: the server compares the
bridge's version (packet header byte 7, `BRIDGE_VERSION` in `crates/proto`) and
the CSP app's layout (`version` in the cars page, `CSP_LAYOUT` in
`crates/server/src/versions.rs`) with its own, and lists mismatches in
`/api/live` → `warnings`. Bump them with any change to the bridge or the
Lua layout.

### Nightly backup

`laptrace-backup.timer` (04:30, enabled by the deploy) runs
`laptrace-server backup`: an online SQLite backup, gzipped into
`~/.local/share/laptrace/backups/`, keeping 14 daily + 8 weekly, then copied to
another computer with rsync when a target is set on the Health page. Restore
with `laptrace-server restore`. Details: [backup.md](backup.md).

## Starting the bridge with the game

### Assetto Corsa (one-time setup)

The deploy puts `laptrace-bridge.exe` in `C:\laptrace\` in the AC prefix
(`<steamapps>/compatdata/244210/pfx/drive_c/laptrace`). With GE-Proton, its
`user_settings.py` can start it with every Proton run in that prefix:

```
"PROTON_REMOTE_DEBUG_CMD": '"<pfx>/drive_c/laptrace/laptrace-bridge.exe" --game ac --wait-for AssettoCorsa.exe,acs.exe --launch \'C:\\Program Files (x86)\\SimHub\\SimHubWPF.exe\''
```

The bridge waits for Content Manager or the game (and quietly exits in Steam's
install-step sessions), starts SimHub if you name it with `--launch`, forwards
telemetry, and stops both 10 s after the game closes.

### AC EVO

EVO runs well on GE-Proton (prefix `<steamapps>/compatdata/3058630`). Don't use
GE-Proton's `user_settings.py` for the bridge: that file applies to every game
run on that Proton version. Set it in **EVO's own Steam launch options**.
GE-Proton reads `PROTON_REMOTE_DEBUG_CMD` from the environment first, and
`user_settings.py` never overrides a variable already set. It also kills the
bridge when the game exits.

1. Copy the bridge into the EVO prefix (the deploy keeps it updated once this
   folder exists):
   `mkdir -p <steamapps>/compatdata/3058630/pfx/drive_c/laptrace && cp target/x86_64-pc-windows-gnu/release/laptrace-bridge.exe $_/`
2. In Steam → AC EVO → Properties → Launch options, put (one line):

   ```
   PROTON_REMOTE_DEBUG_CMD='<steamapps>/compatdata/3058630/pfx/drive_c/laptrace/laptrace-bridge.exe --game evo --wait-for AssettoCorsaEVO.exe' %command%
   ```

   with `<steamapps>` written out in full, and any options you already had
   (such as `PROTON_ENABLE_WAYLAND=1`) before `%command%`. `--wait-for` makes
   the bridge quit quietly in Steam's install-step Proton sessions, which also
   get this variable.
3. The server (`laptrace.service`) needs no change: it takes every game on UDP 8421.
4. Start a session and open `/debug` or `/api/live`: `game` should be `evo`, and
   the page rates should show about 330 Hz physics.

To undo, remove `PROTON_REMOTE_DEBUG_CMD=…` from the launch options.

### ACC and AC Rally

For ACC the same pattern applies with `--game acc --wait-for
AC2-Win64-Shipping.exe` in ACC's launch options (prefix
`<steamapps>/compatdata/805550`). AC Rally (prefix `compatdata/3917090`):
`--game rally --wait-for acr.exe,acr-Win64-Shipping.exe`; see
[ac-rally.md](ac-rally.md).

## AC EVO and ACC decoding

The server decodes both (`crates/server/src/acc.rs`). The layouts come from
documentation and are **not yet checked against a live session**; `/api/live`
says so in `note` until they are.

- **ACC** publishes `Local\acpmf_*` like AC, in Kunos's ACC v1.8/1.9 layout.
  Its graphics page carries every car's position (`carCoordinates`/`carID`), so
  the dashboard map shows the field without a CSP app.
- **AC EVO** publishes `Local\acevo_pmf_*` (not `acpmf_*`): the physics page is
  ACC's, graphics and static are new structs. EVO has no sector index, so its
  laps have no sector splits. Its lap counter field is not documented clearly,
  so the server counts laps itself from the lap timer and last-lap time;
  `/api/live` → `evo_check` shows the game's own lap fields beside that count.

### What a live EVO session still has to confirm

- the section names `acevo_pmf_*` open (bridge log: `opened Local\acevo_pmf_physics`);
- physics: speed, gear, rpm, pedals, `currentMaxRpm` @588;
- graphics: `status` @4, `current_lap_time_ms` @188, `npos` @1244,
  `last_laptime_ms` @2396, `is_valid_lap` @3121, `car_coordinates` @3124,
  `active_cars` @3852, `car_ids` @3940 and the player id @24 (player found on the map);
- static: track @136, layout @169, `track_length_m` @204;
- laps: the server's count matches the game at the line, the lap time matches
  the HUD, and a cut marks the lap "invalid (game)";
- map orientation (AC's left-handed x/z is assumed).
