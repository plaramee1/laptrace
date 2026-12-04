# Livery editor

Paint a car in laptrace and get a skin the game loads. Assetto Corsa is done
first, as a working prototype at `#/livery`. This document covers how AC skins
work, what was found about AC EVO, and the plan from here.

Code: `crates/server/src/livery.rs` (routes, car info, install),
`liverykn5.rs` (the kn5 reader), `liverydds.rs` (DDS read/write);
`web/src/livery.ts` (the page), `livery3d.ts` (three.js view and the stripe
pass), `liverymodel.ts` (layers, maths, file formats; tested in
`livery.test.ts`).

## How AC skins work

A car is `content/cars/<car>/`. It has one or more `.kn5` models and a
`skins/` folder holding one folder per skin.

```
skins/<id>/
  ui_skin.json     {"skinname", "drivername", "country", "team", "number", "priority"}
  preview.jpg      the launcher's picture (Kunos: 1020x574)
  livery.png       the small badge in the skin list (Kunos: 48x48)
  skin.ini         optional: driver suit, helmet, crew
  *.dds            textures that replace the kn5's own, matched BY FILE NAME
```

**The override rule.** The kn5 embeds its textures by name, for example
`Skin_00.dds`. A file of the same name in a skin folder replaces that texture
for that skin. AC matches names case-insensitively, as Windows does. It only
takes the exact name, so a `Skin_00.png` beside it is ignored, and the
editor's output has to be a DDS. Kunos ship uncompressed 32-bit A8R8G8B8 DDS
in their own skins:

- `ks_mclaren_570s/skins/*/leather_seat1.dds` (flags 0x41, 32 bpp, masks
  ff0000/ff00/ff/ff000000)
- `mercedes_sls_gt3`'s `Mercedes_SLS_GT3_Skin_00.dds`

The editor writes that format with a full mip chain. The written file
decodes in ImageMagick as well as in our own reader. It has not been
loaded in the game yet: see "Needs a live check".

**Which texture is the paint.** No file says which one it is. The editor
takes the textures that at least one skin brings its own copy of. It ranks
them by how many model triangles use each as `txDiffuse`, and boosts names
like skin/paint/livery/body/chassis. It sinks names like normal, map, ao,
plate, glass, tyre and rim. On one AC install this picks:

- `Skin_00.dds` for the MX-5 Cup, 911 GT3 R and McLaren 12C GT3
- `Mercedes_SLS_GT3_Skin_00.dds`, `Carpaint_D.dds`, `EXT_Skin.dds` and
  `car_chassis.dds` for the cars that use those names

The page shows the choice. The API lists the others, so a picker can follow.

**The alpha channel is not transparency.** The car shader reads the paint's
alpha. The MX-5 Cup's Official skin uses it as a mask over its own decals
(the old "55" and SKYACTIV show up in it), so copying it would leave the old
decals as a gloss pattern on a new livery. The editor writes one alpha over
the whole texture: the base skin's most common value, which is the plain
body's.

**The kn5 format.** A kn5 is little-endian, laid out like this:

1. `sc6969`, then a version. Versions above 5 have one more u32.
2. The textures: name, then a whole DDS file.
3. The materials: shader, properties, and `txDiffuse` and other slots.
4. A tree of nodes:
   - class 1: transform, a 4x4 row-major matrix applied to row vectors
   - class 2: mesh, 44-byte vertices (position, normal, UV, tangent), u16
     indices, material, LOD range, bounding sphere and a renderable flag
   - class 3: skinned mesh (the driver), which the editor reads past

The reader read every one of the 334 kn5 of one AC install, Kunos cars and mods,
without error. A model is accepted only when the reader ends exactly on its
last byte.

**Encrypted or obfuscated mod kn5 are not supported.** Some mods (the
`rize_*`, `traffic_aegis_*` and `wm_*` cars tried) have texture sizes
that run into garbage. The reader refuses them and the page says "protected
or unusual kn5". Nothing tries to decrypt them.

**UVs outside 0..1.** The MX-5's paint UVs sit at v -1..0, and the game's
wrapping sampler reads that as 0..1. The browser shifts each mesh by whole
units into 0..1, which gives the same pixels with wrapping on. The 3D view
wraps as the game does.

**Which model the 3D view uses.** The 3D view loads the lightest LOD that
still wears the paint (`*_lod_b.kn5` or `*LodB*`): 0.85 to 2.2 MB of mesh on
the cars tried. The full model is still read for the texture list. The kn5
is drawn as stored: mirroring x, which the left-handed track maps need,
would mirror the decals' text here.

## The prototype (`#/livery`)

**Car and view**

- Pick an AC car. Kunos cars are listed first, because their models always
  read.
- The car is shown in three.js, with the paint as a live canvas. It renders
  on demand and held 60 fps while orbiting, in Chrome on a laptop.
- The UV layout is shown beside the car: the paint texture with the
  model's UV edges over it.

**Layers**

The layer list is ordered, with show/hide, up/down, duplicate and delete.

- **Base**: a colour, the base skin's paint faded in ("Original paint"), and
  its shading multiplied over everything ("Shading", off by default because
  decorated skins bring their decals with it).
- **Stripes** and **Side band** are painted in the car's own space by a GPU
  pass. It draws every paint triangle at its UV position and colours it by
  where the triangle is on the car. A stripe therefore runs on across the
  bonnet, roof and boot even though they are separate islands in the
  texture.
  - Stripes stay on surfaces facing up, forward or back; bands stay on the
    sides.
  - Settings: count, width (m), gap, offset; band bottom/top and side.
- **Shape** (rectangle, rounded corners), **Circle**, **Number**, **Text** and
  **Picture**: decals in texture space.
  - Move, scale and rotate them on the UV view with handles. Shift scales
    freely.
  - Wheel to zoom, drag to pan.
  - Arrow keys nudge; Delete removes.
- **Tap the car** to drop the selected decal at that point. It is turned
  upright: the sky is up on the sides, the windscreen on the bonnet.
- Mirror is set automatically where an island is mapped mirrored, and can be
  changed by hand.
- Undo/redo covers 100 steps (Cmd/Ctrl+Z, Shift+Cmd/Ctrl+Z). The project is
  kept in the browser per car.
- Numbers and text use Russo One (SIL OFL 1.1, `web/public/fonts`, in
  NOTICE).
- Pictures are the user's own PNG/JPEG/WebP/SVG, kept to 2048 px. No logos,
  marks or art ship with laptrace.

**Install skin** writes `skins/lt_<name>/`. The folder is always new:

- If the name exists, it becomes `_2`, `_3`, and so on.
- It is written to a hidden temp folder and renamed in one step.
- An existing skin is never written to.

It contains:

- the base skin's other files (glass, plates, MAP textures, skin.ini)
- the paint as an uncompressed DDS under the model's own spelling of the
  texture name
- `ui_skin.json`
- `preview.jpg`, rendered from the 3D view at 1020x574
- `livery.png`, a 48x48 badge
- `laptrace-livery.json`, which marks the skin as ours and keeps the layers,
  so the livery can be reopened later

It then appears in the AC launcher's skin strip. The launcher re-reads the
car list on the next call, and the Drive panel links to the editor ("Paint a
livery").

**Phone.** The 3D car or the UV layout is shown one at a time, with the
panel below. Viewing, the base colour, the number and text, placing by tap
and installing all work on a 390 px wide screen. Precise handle work is a
desktop job.

**Tests**

- Server tests (`cargo test -p laptrace-server livery`) build a car folder
  in a temp dir with a synthetic kn5 and DDS skins. They cover:
  - the paint and LOD choice
  - texture serving
  - the mesh format
  - install round-trip and alpha
  - never overwriting, with a second install going to `_2`
  - refusal of bad names, paths and textures
- The ignored test `real_car_copy` copies a real car folder to a temp dir,
  installs into the copy and reads it back. It was run for
  `ks_mazda_mx5_cup`, `ks_porsche_911_gt3_r_2016` and `mercedes_sls_gt3`.

  ```sh
  LAPTRACE_LIVERY_CAR=<ac>/content/cars/<car> cargo test -p laptrace-server real_car_copy -- --ignored --nocapture
  ```

- Web tests (`livery.test.ts`) cover the layer maths, handles, placing
  orientation, stripe and band rules, undo, storage, the LVM1 mesh and LVI1
  upload formats, and folder names.

## Needs a live check (in the game)

1. Install a livery on the MX-5 Cup and drive it in AC. Check that:
   - the paint shows
   - the gloss is even
   - the alpha choice holds
   - the number reads the right way round on both doors
2. The skin also shows in Content Manager's skin list. CM reads the same
   files.
3. Try one mod car and one Kunos GT3 car whose paint is not called
   `Skin_00`.

## AC EVO: verdict

**Not now.** EVO has no texture livery editor that writes files to disk, and
it does not load user textures in any form found so far. Writing EVO
liveries is a *maybe* for a later phase, and two routes are open. Research
was read-only (build 25170311). Nothing was written in the game
folder or its Proton prefix.

**Verified**

- **Where saves live.** The prefix is
  `compatdata/3058630/pfx`, and saves are in
  `drive_c/users/steamuser/Saved Games/ACE`.
  - There is no `ExternalLiveries`, `SavedCars` or mods folder there yet.
  - There are no livery, decal, DDS or PNG files in the prefix.
  - There is no Steam Cloud data for EVO.
- **The save format.** `garage.drivergarage` is 24 bytes: only
  `selected_car_pguid` and `version=7`. Every save file is plain protobuf,
  with no header, compression, signature or checksum. laptrace already
  rewrites `selected_car_pguid` (evolivery.rs).
- **The paint shop is a customiser, not a layer editor.** Per the exe's
  protobuf descriptors and content.kspkg, it changes:
  - the design (a visual preset)
  - per-channel colours, with roughness, metalness, clear coat and emissive
    per channel
  - rims and parts
  - number decals: seven integer slots (front, doors, roof, rear)

  There are no decal ids, no layers and no texture upload.
- **What it saves.** The UI's `save()` calls
  `CUSTOMIZATION.saveFinalCar(key)`, which sends `UpdateCurrentFinalCar`.
  A saved car is a `CarFinalStateData` with:
  - car, actor and body data
  - rims and parts
  - `custom_textures` (map<string,string>)
  - `number_decal_indexes`
  - a `livery_linker` GUID

  `DriverGarageData` holds the `sandbox_cars` and `purchased_cars` lists for
  them.
- **Which presets can be changed.** `VisualCarPresetData` has
  `is_ingame_customizable`, which is set on most presets, and
  `is_externally_customizable`, which is set only on the plain "99" presets
  (e.g. 296 GT3 "Plain").
- **External liveries.** The exe scans an `ExternalLiveries` folder for
  `*.json`, parsed as `ExternalLiveryData`:
  - `car_guid`
  - `livery_linker`
  - material slots, each with a base colour, roughness, metalness and
    clear-coat texture path, colour channels and a
    `splat_map_replacement_texture_path`

**Inferred, not verified**

- **External liveries** look like the official route for custom art, likely
  tied to the SDK. It is unknown whether the texture paths accept DDS/PNG
  or only cooked `.texture` files. The exe's DDS/WIC import code looks like
  editor-side cooking, which points to cooked files.
- **Garage route.** Appending a `sandbox_cars` entry with chosen channel
  colours and number decals to `garage.drivergarage` is plausible, since
  the schema is known and there is no checksum. It is unconfirmed that the
  game writes there on Apply, or that it accepts a hand-built entry.
- **To settle both:** apply one change in the paint shop, then diff
  `garage.drivergarage` and the save folders. That needs someone at the
  game; the research did not drive it.

## Phased plan

| Phase | What | Effort |
|---|---|---|
| 1 (this PR) | AC prototype: car pick, 3D + UV views, base colour, projected stripes/bands, shapes, number, text, pictures, tap-to-place with auto-orient, undo, browser save, install as a new skin, launcher link. kn5 + DDS readers/writer. | done |
| 2 | Live check in AC (above), then fixes: alpha/gloss per layer (a "finish" per layer: gloss/matte/metallic written to the alpha or a `_MAP` copy), DXT5/BC3 compression option for smaller skins (~4 MB instead of 22 MB), texture picker when the guess is wrong. | 1–2 days |
| 3 | Reopen an installed livery from `laptrace-livery.json` and re-install over **our own** skins only (with a backup); delete our skins; duplicate a livery to another skin of the same car. | 1 day |
| 4 | Better painting: mirrored decal pairs (both doors from one layer, using the model's symmetry), number roundels/plates as a preset, gradient and pattern fills, more OFL fonts, decal bleed past UV seams (dilation), a free-hand brush on the 3D model. | 2–4 days |
| 5 | Templates: export the UV layout + shading as PNG for Photoshop/GIMP users; import a finished PNG as the paint. | 0.5 day |
| 6 | EVO, after the experiment above: if the garage route holds, an EVO tab that sets per-channel colours and number decals on a car (the in-game editor's own model); if external liveries take plain textures, a writer for `ExternalLiveries/*.json` + textures on the "99" presets. Never written while EVO runs; backups as `evolaunch` does. | 2–5 days, after a 1-hour live experiment |

Not planned: encrypted/obfuscated kn5 mods; distributing any brand logos or
sponsor marks; copying the look or workflow of other livery apps.
