# AC EVO car setups (#119)

Research for "show the EVO setup used on the session page". Inspected read-only
on 2026-11-30 on a Linux PC (Proton); the EVO build is in `docs/evo-launcher.md`.
Nothing in the prefix or the game folder was changed.

## Short answer

- **The built-in presets are readable (#167).** Each car ships its presets in
  `content.kspkg` as `content\cars\<car>\data\setup\<name>.carsetup`, a bare
  `CarSetupData` protobuf, with `<name>.carsetuplimits` beside them (the menu's
  step, range, unit and click table). `crates/server/src/evosetups.rs` reads
  them, `GET /api/evo/presets` serves them and `#/evo/setups` shows and diffs
  them. Details in section 0.
- **The MoTeC files hold no setup values.** They hold telemetry channels and the
  car name only. The `preset_296gt3_mech_1` in their file names is the car's
  **mechanical variant**, not a setup (below). Re-checked 2026-12-01: the `.ldx`
  files still hold lap beacons only.
- **EVO's setup format is known from the game itself.** The executable embeds
  its protobuf schemas, including `CarSetup.proto`. Every setup value is listed
  below with its field number.
- **Saved setups are `.carsetup` files** in
  `Saved Games/ACE/Car Setups/<car>/<track>/`. That folder did not exist on the PC
  inspected: no custom setup has been saved. Since the built-in presets are the same
  message, `evosetup.rs`'s decoder is now checked against real files; only the
  folder layout of saved ones is unconfirmed.
- `crates/server/src/evosetup.rs` reads them and `GET /api/evo/setups` lists them
  with every value decoded. The presets page adds any it finds to their car.
  The session page is not wired to it yet, because nothing says which setup a
  session used (below).

## 0. The built-in presets (checked 2026-12-01, build 25170311)

There is no `.mecha` file: the issue's name was a guess. What the package holds,
per car:

| File | What |
| --- | --- |
| `data\setup\<name>.carsetup` | one preset: a bare `CarSetupData` (section 2), no header. 112 in the package, 1–3 per car; `data\setup\bak\` holds one old copy, skipped |
| `data\setup\<name>.carsetuplimits` | `CarSetupDataLimits`: the same tree as `CarSetupData`, each leaf a `SetupSettingLimits`. 81, one per car, two or three for cars with tuning parts (BMW M2 stock/performance, 992 Cup) |
| `data\<car>.car` (`CarData`) | names the default preset and limits as plain path strings |
| `presets\*.mechanicalcarpreset`, `*.carfinalstate`, `*.visualcarpreset` | the car's variant (parts, rims, livery), not a setup. A preset's `final_state_name` (field 9) names the `carfinalstate` it was made for |
| `system\car_setups.table` | only the SF-25, which keeps per-track presets in `sf25_setups.table` (not read yet) |

Read with the same package reader as the launcher (`evocontent.rs`: table in the
last 64 MiB, XOR key = last 8 bytes; `.carsetup` entries have the XOR flag).

**`SetupSettingLimits`** (from `CarSetupLimits.proto` in the exe, 4,681 bytes at
offset 90,045,504): `step` (1, float), `min` (2), `max` (3), `is_modifiable` (4,
bool: the menu lets you change it), `hide_value` (5, bool: the menu shows clicks,
not the value), `lut` (6, string: a curve file), `unit` (7, string: `PSI`, `DEG`,
`N/m`, `Ns/m`, `deg`, often empty), `fractional_digits` (8, int32), `curve` (9,
`CurveDataEx`: repeated entries (1), each x = click (1), y = value (10)),
`treat_as_boolean` (10), `is_negative` (11). Limits keep `collar_positions` where
the setup says `collar_positions_mm`; `CarSetupDataLimits` adds
`use_single_compound` (100).

**Values are physical, not clicks.** The 296 GT3 `safe` preset stores front ARB
56,800 (N/m), and its limits' curve maps click 4 to 56,800; pressure 24.5 with
step 0.1 psi; wheel rate 300,000 N/m. Where the menu counts clicks
(`hide_value`), the page shows "click n/N" from the curve, or from
(value − min) / step + 1. Whether EVO numbers clicks from 1 is not confirmed.

**Order of repeated values.** `suspensions`, `dampers`, `alignments` and
`collar_positions_mm` have four entries; [0] and [1] always match the front
limits and [2], [3] the rear (wheel rate 300,000 vs 210,000 on the 296), so the
order is FL, FR, RL, RR (left before right is assumed: no preset is asymmetric).
`arbs` and `brake_ducts` are [front, rear] (the front ARB curve is
`FrontARBLut_hard.curve`).

**proto3 leaves zeros out.** A preset with compound 0 has no `compound` field;
the page shows 0 where the limits know the setting.

**Which limits a preset uses.** One limits file: that one. Several: the one whose
name shares a word with the preset's beyond the car's own name
(`ks_bmw_m2_coupe_performance` → `limits_m2_coupe_performance`), else the one
`CarData` names.

**Units shown.** The limits' unit where set (`DEG` → °, `PSI` → psi). Otherwise
laptrace adds: fuel L (the game log says "setup with 30 L"), brake bias and
torque %, ride heights and spring collars mm, diff ramps °, and bump/rebound
stop range in mm (stored in metres: −0.037). Bump-stop rates, diff power/coast/
preload and the electronics have no unit in the files and get none.

## 1. The MoTeC files

`Saved Games/ACE/MoTec/<car>/<track>/<car>_<mech preset>_<track>_<date>.ld` + `.ldx`.
EVO writes one per session (it has a `SaveMoTecCommand { car_id, file_name }`).
Five exist, all `Ferrari 296 GT3/KyalamiGP`.

**`.ld`** (MoTeC i2 binary log, the community-documented layout):

| Header field | Value |
| --- | --- |
| date, time | `29/11/2026`, `22:51:23` (local) |
| driver, venue, short comment | empty |
| event name, session, comment | `empty` |
| vehicle | `Ferrari 296 GT3` |

Then 64 channels: `LAP_BEACON`, `G_LAT`, `ROTY`, `STEERANGLE`, `SPEED`,
`THROTTLE`, `BRAKE`, `GEAR`, `G_LON`, `CLUTCH`, `RPMS`, `SUS_TRAVEL_*`,
`BRAKE_TORQUE_*`, `BRAKE_TEMP_*`, `TYRE_PRESS_*`, `TYRE_TAIR_*`,
`WHEEL_SPEED_*`, `BUMPSTOPUP_TRAVEL_*`, `WHEEL_SR_*`, `{L,C,R}_SURF_TEMP_*`,
`FUEL`, `AERO_HEIGHT0..3`, `AERO_BALANCE`, `LSD_LOCKING_TORQUE`, `AIR_TEMP`,
`ROAD_TEMP` (`_LF/_RF/_LR/_RR` = per wheel). No string anywhere in the file
names a setup or holds a setup value.

**`.ldx`** (XML): only the lap beacons:
`<Marker ClassName="BCN" Name="0, id=99" Time="3.1569e+07" />`, one per lap, time
in µs. No setup.

**The file name.** `preset_296gt3_mech_1` is the same name the game log prints when
the car is picked:

```
onSetPlayerCurrentCarCommand: Set new car … content\cars\ks_ferrari_296_gt3\presets\preset_296gt3_mech_1.mechanicalcarpreset
```

`.mechanicalcarpreset` is `MechanicalCarPresetData` in `Customization.proto`:
`brand`, `description`, `is_oem`, `compatible_rim`, `tyre_compound`,
`visual_preset_paths`, `compatible_part_paths`, `car_specs`, … It is the car's
version or spec (which parts, rims and tyres), not springs, dampers or wings.
It lives inside the encrypted `content.kspkg`. So the MoTeC files give us the car
variant and nothing about the setup.

**The channels are worth a separate look.** `BUMPSTOPUP_TRAVEL`, `AERO_HEIGHT`,
`BRAKE_TORQUE` and `LSD_LOCKING_TORQUE` are not in laptrace's 12 lap-sample
fields, and may not be in EVO's shared memory at all. Reading `.ld` channel
data is a separate feature, so no reader for it here.

## 2. The setup format, from the executable

`AssettoCorsaEVO.exe` embeds its protobuf `FileDescriptorProto`s, 92 of them. To
pull them out: find `0x0a <len> "<name>.proto"`, take the bytes while they parse
as protobuf fields, then decode with
`protoc --decode=google.protobuf.FileDescriptorProto google/protobuf/descriptor.proto`.
`CarSetup.proto` is 2,064 bytes at file offset 90,065,504 in this build.

`CarSetupData` (all floats unless noted, field numbers in brackets):

| Message | Fields |
| --- | --- |
| `CarSetupData` | mechanical_balance (1), suspensions[] (2), dampers[] (3), alignments[] (4), electronics (5), aero (6), fuel_strategy (7), final_state_name string (9), version int32 (10), is_setup_shared bool (11) |
| `MechanicalBalance` | arbs[] (1), steer_ratio (2), brakes (3), differential (4) |
| `BrakeSettings` | front_bias (1), torque_multiplier (2), brake_ducts[] (3) |
| `DifferentialSettings` | power (1), coast (2), preload (3), friction_faces (4), power_ramp_deg (5), coast_ramp_deg (6) |
| `SuspensionSettings` | wheel_rate (1), bump_stop_up (2), bump_stop_down (3), helper_rate (4), helper_range (5) |
| `BumpStopSettings` | range (1), rate (2) |
| `DamperSettings` | slow_bump (1), fast_bump (2), slow_rebound (3), fast_rebound (4) |
| `TyreAlignment` | pressure (1), camber (2), toe (3), caster (4), static_camber (5), toe_out_linear (6), compound (7) |
| `ElectronicsSettings` | tc1 (1), tc2 (2), abs (3), engine_map (4), telemetry_laps_to_record (5), esc (6), turbo_boost_lv (7), ers_deployment_map (8), ers_recharge_lv (9), ers_heat_charging (10), ebb (11) |
| `AeroSettings` | collar_positions_mm[] (1), front_target_height (2), rear_target_height (3), front_wing_angle (4), rear_wing_angle (5) |
| `FuelStrategy` | fuel (1) |

Alongside it are `CarSetupLimits.proto` (`SetupSettingLimits`: step, min, max,
lut, unit, fractional_digits, so the menu's "click" values come from there) and
`CarSetupDataUnits`. The setup screen's messages are `CarSetupRequestPresetList
{ version, car, track }` → `filenames[]`, then `…LoadPreset`, `…SavePreset` and
`…DeletePreset { filename }`. `CarSetupCommand { car_id, car_setup:
CarSetupData }` sends a setup to physics, and the log prints
`CarSetupCommunication::onSessionChanged` and `FUEL car … setup with 30 L` when
it does.

**Answered by the built-in presets (section 0):** a `.carsetup` is a bare
`CarSetupData`; values are physical units; repeated entries are FL, FR, RL, RR.
Still open for a *saved* setup: only that it is written the same way.

## 3. Where custom setups are saved (public sources)

- **`Saved Games\ACE\Car Setups\<Car>\<Track>\<name>.carsetup`**, per EVOHUB,
  which has downloadable setups and says "Save a setup once in game" if the
  folder is missing. The `.carsetup` extension is also a literal string in the
  executable, and the preset list is asked for per car and track, which fits.
- `Saved Games\ACE` replaced `Documents\ACE` in 0.5.2 (Kunos patch notes). Guides
  that say `Documents\ACE` or "Documents/ACEvo" are older.
- One guide (Patagonia Sim Racing, June 2026) says EVO has no setup import or
  export. That is out of date given the files above.
- **`.mecha` does not appear anywhere**: not in the executable, the prefix or
  public sources. The presets are `.carsetup` files inside the package
  (section 0); `.mechanicalcarpreset` is the car variant (section 1).
- EvoForge, kspkg.app and the ace-kspkg notes deal with `content.kspkg` mods.
  None of them documents setups. The official SDK (0.7) is for cars only.

Sources: evohub.gg/setups, setupsmarket.com, wheresmysave.blog (verified
2026-10-01), support.505games.com 0.5.2 patch notes,
configuracion.patagoniasimracing.cl, and the strings and descriptors in
`AssettoCorsaEVO.exe` itself.

## 4. What to do in the game (once, about 5 minutes)

1. Start EVO with the **Ferrari 296 GT3 at Kyalami** (or any car), practice,
   and open **Setup** in the pits.
2. **Load default** first, so every other value is the default.
3. Change exactly these, and note the values the menu shows:
   - **Fuel** → 42 L
   - **Brake bias** (front) → one click forward from default
   - **Rear wing** → +2 clicks
   - **Front-left camber** only → one click more negative
   - **ABS** → one step up
4. **Save** as `laptrace-test`.
5. Save the **default** too, unchanged, as `laptrace-default`.
6. Then whoever continues this work runs (read-only):

   ```sh
   ls -la "<steamapps>/compatdata/3058630/pfx/drive_c/users/steamuser/Saved Games/ACE/Car Setups/"*/*
   curl -s localhost:8420/api/evo/setups   # once this PR is deployed
   protoc --decode_raw < ".../laptrace-test.carsetup"
   ```

   Comparing the two files shows the format: the fields that differ are the five
   changes. The fuel value (42 vs 30) settles the units, and the camber one
   settles which wheel is `[0]`.

   `<steamapps>` is your Steam library's steamapps folder (by default
   `~/.local/share/Steam/steamapps`).

If no `Car Setups` folder appears, search the prefix for the newest file:
`find …/pfx/drive_c/users/steamuser -newer …/account.printabledriveraccount -type f`.

## 5. Follow-up, once a file is decoded

- Confirm or fix `evosetup.rs` against the two files. Add them as test fixtures
  and label the values with units from `CarSetupLimits`.
- **Which setup a session used.** EVO does not log the setup's file name on
  load, and EVO's shared memory has no setup page. Options, best first:
  1. Match by time: the most recently saved or loaded `.carsetup` for that car
     and track before the session's first lap. This is weak if he loads without
     saving.
  2. Match by values: fuel at the start, and ABS/TC/engine map/brake bias from
     shared memory, compared against each saved file.
  3. Read the `CarSetupCommand` from the game. Not possible without hooking
     the game. Out of scope.
- Then show "EVO setup: laptrace-test (saved 13:02)" on the session page, with a
  diff against the default.
