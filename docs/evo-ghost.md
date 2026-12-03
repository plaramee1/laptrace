# AC EVO native ghost files (#207)

What AC EVO's own ghost car is, where it lives on disk and what is in the file, taken by
disassembling `AssettoCorsaEVO.exe` (build of 2026-11-28, 101 068 288 bytes), on a Linux PC. No real
`.ghost` file has been seen yet. A sample from the game is the next step (see the end).

Code: `crates/server/src/evoghost.rs` (reader, writer, laptrace lap → ghost, tests).
Tools: `tools/evo-ghost/` (`ghost_dump.py` to read a file, plus the disassembly scripts).

## Summary

- **Local, unsigned, uncompressed.** A ghost is a small binary file: a header plus 32-byte frames
  at 15 Hz. No checksum, no signature, no compression. The reader checks only two marker words
  (`0x7b`) and caps each header string at 1000 bytes.
- **Off by default.** It is a gflags flag, `ghostcar_enabled` ("enable ghost car"), default
  false, set on the game's command line. It is not in the menus.
- **One file per car and track:** `Saved Games/ACE/GhostCar/ACEVO__<car id>_<track>.ghost`
  (two underscores: the game writes `"ACEVO_"`, then `"_"`).
- **Best lap only.** On each completed lap the game keeps the lap if it is faster than the one
  it holds (lap ms compared as int, starting at `INT_MAX`), raises `NewGhostCarAvailable`, and
  saves the file on the next update ("Saving ghost cars" in the log).
- **Loaded when the player's car is created**, if the flag is on and the file exists
  ("Loading ghostcar {}" in the log).
- **Online is separate.** `fetch_ghost` is one of the `FetchS3DataRequest` kinds in the backend
  protocol (with `fetch_setup`, `fetch_microsectors`, `fetch_hotstint`): ghosts from the online
  leaderboards are downloaded, but local files do not need the server.

## File layout

Written by `0x141982e30` (`std::ostream::write` calls only), read by `0x14197bb60`:

| Type | Field | Notes |
|---|---|---|
| u16 | version | `1`. The reader reads it and does not check it. |
| u32 + bytes | string A | GhostCarData +0x00. No code path found that sets it: empty. |
| u32 + bytes | string B | GhostCarData +0x20. Same: empty. |
| u32 | lap ms | GhostCarData +0x40, the completed lap's time. The controller compares a new ghost against it. |
| f64 | duration s | GhostCarData +0xcc8, the recorder's clock at the end of the lap (≈ lap ms / 1000). |
| u32 | `0x7b` | "corrupted header" if not. |
| u32 | frame count | |
| 32 × count | frames | raw `std::vector<Frame>` memory |
| u32 | `0x7b` | "corrupted frames" if not. |

Not in the file: GhostCarData +0x48..+0x78 (the recorder's sampling state) and +0x90..+0xcc8
(a 3 KB physics-state template the playback copies every frame before it overwrites transform and
inputs). After a load that template is default-built, so the ghost's look comes from the session,
not the file.

### Frame (32 bytes)

Built by `0x141942c80` while recording, read back by `0x14198ba40` during playback:

| Off | Type | Field | From (recording) | To (playback) |
|---|---|---|---|---|
| 0x00 | f32 × 3 | position x, y, z | car matrix row 3 (translation, `+0x30..0x38`) | |
| 0x0c | f16 × 3 | rotation, radians | Euler angles from the car matrix | |
| 0x12 | u8 | steer | state `+0x2a8`, −1..1 → 0..255 | state `+0x2a8` |
| 0x13 | u8 | gas | state `+0x754` (processed gas), 0..1 → 0..255 | state `+0x2ac` |
| 0x14 | u8 | brake | state `+0x2b0`, 0..1 → 0..255 | state `+0x2b0` |
| 0x15 | u8 | — | never written (stack garbage) | unused |
| 0x16 | u16 | — | 0 | unused |
| 0x18 | f64 | time | seconds since the lap started | interpolation key; `×1000` into state `+0x768` |

- **Rotation** (`0x142867650`, from a row-major 4×4 matrix `m`, row 2 = forward):
  `r0 = −atan2(m8, m10)` (−yaw), `r1 = atan2(m9, √(m1² + m5²))` (pitch),
  `r2 = atan2(sin(yaw)·m6 − cos(yaw)·m4, cos(yaw)·m0 − sin(yaw)·m2)` (roll).
  Each is stored as an IEEE half float by a table conversion that truncates.
- **Quantiser** (`0x14106ac00`): clamp to [lo, hi], `(v − lo) / (hi − lo) × 255`, truncate.
  Playback reverses it and lerps between the two frames around the clock.
- **Rate**: an interval of `1 / 15` s (`1.0 / [recorder+0x2778]`, which the constructor sets to
  15), also on a tick count. The vector is reserved for 15 × the expected lap length.
- Only the player's car is recorded: one recorder slot (`+0xd68` current lap, `+0x1a40` best).

### Name and folder

Save is `0x1419838c0`, load is `0x14197f740`, both `(ResourceContext, name, SettingsManager,
GhostCarData)`, run as jobs from PlatformCore (`0x141325940` saves; `0x14132e1b0`, the
`onGameCarCreatedEvent` handler, loads). Folder: the settings' save root (`Saved Games/ACE`)
`/ "GhostCar" / (name + ".ghost")`. The name is streamed as
`"ACEVO_" << "_" << car << "_" << track`:

- `car` is the car entry's string at `+0xd88`: the content id. The replay namer uses the same
  field, and replays on that PC are named `..._ks_mazda_mx5_nd_cup_Laguna Seca.rpy`, so this is
  `ks_mazda_mx5_nd_cup`.
- `track` is `[track info + 0x30]`. The replay namer uses a different field of the same object
  (`[[+0x38] + 0x10]`, the display name, "Laguna Seca"). This one could be the display name, the
  id (`laguna_seca`) or the layout. **A real file settles it.**

### How it is turned on

`ghostcar_enabled` is registered at `0x1401d7e80` with gflags' `DEFINE_bool` registrar (the
binary has gflags: `flagfile`, `fromenv`, `undefok`, "unknown command line flag"). The startup
code at `0x1406a27c0` reads `-vr`, `-log_file`, `-no_intro`, `-direct`, … from
`CommandLineToArgvW` and passes the arguments to the gflags parser (`0x140189e86`). So it is
set on the game's command line, for example Steam launch options `%command% --ghostcar_enabled`.

The load also needs `[car type + 0x34] == 2` (meaning not confirmed: probably "player car" or the
session kind) and a flag on the game-mode object at `+0x1a70` to be clear.

## laptrace → ghost

`evoghost::from_columns` turns a stored lap into a ghost:

- resampled to 15 Hz on the lap clock (linear between laptrace's ~60 Hz samples);
- position = laptrace `x, y, z` (the shared-memory car coordinates; assumed to be the same world
  space as the car matrix: **needs the sample to confirm**);
- heading = `atan2(dx, dz)` of the path (laptrace has no orientation), stored as −yaw; pitch from
  the slope; roll 0; heading is held when the car is below ~0.5 m/s;
- steer, gas, brake from laptrace (steer is already −1..1 in EVO laps);
- strings empty, lap ms = the lap's time, duration = lap ms / 1000.

`GET /api/laps/{id}/evo.ghost[?car=ks_…&track=…]` returns it as a download named like the game's
file. It answers 404 unless the server runs with `LAPTRACE_EVO_GHOST=1`. It never writes a file,
and nothing in laptrace writes into the game folder or the Proton prefix.

## Producing a sample

1. Steam → AC EVO → Properties → Launch options: `%command% --ghostcar_enabled`
   (laptrace's launcher runs `steam -applaunch 3058630`, so the Steam option applies to it too).
2. One Practice (or Hotlap) session, any car and track, 2–3 clean timed laps, then back to the
   menu and quit.
3. Look in `…/compatdata/3058630/pfx/drive_c/users/steamuser/Saved Games/ACE/GhostCar/` for
   `ACEVO__*.ghost`, and in the newest `Saved Games/ACE/Logs/log-*.txt` for "Saving ghost cars"
   and "Loading ghostcar".
4. Copy the file out of the prefix (do not edit it there) and run
   `python3 -I tools/evo-ghost/ghost_dump.py <copy>`: it should read cleanly, at ~15 Hz.
5. Start a second session with the same car and track: the ghost car should appear.

If no `GhostCar` folder appears, the flag did not take. Try `-ghostcar_enabled=true` instead, and
check the log for "unknown command line flag".

What the sample settles: the track part of the file name; the two header strings; that laptrace's
`x, y, z` match the file's positions (overlay one of your laps on the dump); the yaw sign;
and whether a laptrace-written file then loads in place of the game's own (back up the game's file
first).
