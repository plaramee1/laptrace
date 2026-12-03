# Assetto Corsa in the launcher (#148)

Page `#/ac/launch`, server `crates/server/src/aclaunch.rs`. Read on 2026-12-01
on a Linux PC (Proton), with Content Manager (CM) 0.8.2895 and CSP 0.3.1.

## Content

Read from `LAPTRACE_AC_ROOT` (`…/steamapps/common/assettocorsa`), never written:

- cars: `content/cars/<id>/ui/ui_car.json` and `skins/*/{ui_skin.json,preview.jpg}`;
- layouts: `content/tracks/<id>/ui[/<layout>]/{ui_track.json,preview.png,outline.png}`,
  with a model list (`models[_<layout>].ini` or `<id>.kn5`); an AI line is
  `[<layout>/]ai/fast_lane.ai`;
- weather: `content/weather/<id>/weather.ini`.

## race.ini

`Documents/Assetto Corsa/cfg/race.ini` in prefix 244210, found through Steam's
library folders. Written as CM does (gro-ove/actools,
`AcTools/Processes/Game.Properties.cs`); keys laptrace does not set stay. CM's
file rewritten for the same race is the same file, except the AI cars' names
and skins and `__CM_DRIVEN_DISTANCE`, which only CM's records hold.
Backups: `ac-backups/<ms>/cfg/race.ini` beside the database.

## Starting

`steam -applaunch 244210 "acmanager://race/config?configFile=C:/users/steamuser/Documents/Assetto+Corsa/cfg/race.ini"`

On that PC AC's `AssettoCorsa.exe` is CM. This URI makes CM start the race in that
file (`AcManager/Tools/ArgumentsHandler.Race.cs`, `ProcessRaceConfig`) with its
own assists, control presets and track time zone, then starts `acs.exe` as for
its own Drive button. `acs.exe` started outside Steam hangs on that PC.

## Testing

`LAPTRACE_AC_DOCS=<folder with cfg/race.ini>` writes to that copy and never
starts the game. The real install, read-only: the ignored test
`aclaunch::tests::real_install`.
