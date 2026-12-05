# Livery editor

Paint a car in laptrace and get a skin the game loads: Assetto Corsa at
`#/livery` (**Car → Livery editor**) and ACC at `#/livery/acc`. This document
covers how it works, what was found about AC EVO, and the plan from here. How
to use it: [guide/liveries.md](guide/liveries.md).

Code: `crates/server/src/livery.rs` (routes, car info, install),
`liverykn5.rs` (the kn5 reader), `liverydds.rs` (DDS read/write, DXT5),
`liveryfinish.rs` (finish: alpha and `_MAP`), `liveryskins.rs` (our own
skins: reopen, update, duplicate, delete); `web/src/livery.ts` (the page),
`livery3d.ts` (three.js view and the projection pass), `liverymodel.ts`
(layers, maths, file formats; tested in `livery.test.ts`), `liverydecal.ts`
(decals painted through the car, mirrored pairs, seam bleed; tested in
`liverydecal.test.ts`), `liveryfill.ts` (fonts, number plates, gradient
and pattern fills; `liveryfill.test.ts`), `liverybrush.ts` (the brush on
the 3D car; `liverybrush.test.ts`). A tinted detail texture is handled by
`liverydetail.rs` and `liverydetail.ts`; ACC by `accliv.rs` and `accliv.ts`.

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

With **Compress** off the editor writes that format with a full mip chain
(the default is DXT5, below). The written file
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

The page shows the choice, and **Paint texture** (in Base, when the car has
more than one candidate) picks another one when the guess is wrong; the
editor then starts again on that texture.

**The alpha channel is not transparency.** The car shader reads the paint's
alpha. The MX-5 Cup's Official skin uses it as a mask over its own decals
(the old "55" and SKYACTIV show up in it), so copying it would leave the old
decals as a pattern on a new livery. Where a layer's finish is "as the base
skin", the editor writes the base skin's most common alpha, which is the
plain body's. See "Finish" for what the alpha means.

**Finish (gloss, matte, metallic).** Read from the kn5 of the MX-5 Cup, the
911 GT3 R 2016 and the SLS GT3 (`cargo test -p laptrace-server
paint_materials -- --ignored --nocapture` with `LAPTRACE_LIVERY_CARS`):

| Car | Paint material | `txDetail` | `txMaps` | Paint alpha in Kunos skins |
|---|---|---|---|---|
| MX-5 Cup | `EXT_Carpaint`, `ksPerPixelMultiMap_damage_dirt`, `useDetail` 1, `isAdditive` 2 | `metal_detail.dds` x35 | `Skin_00_MAP.dds` (only `00_official` brings a copy) | 0 on 74-80% (body), 255 on 20-24% (its decals) |
| 911 GT3 R 2016 | `EXT_Carpaint`, same shader, `useDetail` 1 | `metal_detail.dds` x55 | `Skin_00_MAP.dds` | 0 and 255 about half each, some 233 |
| SLS GT3 | `EXT_Carpaint`, same shader, `useDetail` 1 | `metal_detail.dds` x40 | `Mercedes_SLS_GT3_Skin_00_MAP.dds` | 255 everywhere |

The same texture also paints plastic, rubber and carbon parts (other
materials, other details), which is why the alpha is only changed where a
layer asks for it. What follows from the shader (`useDetail` 1):

- the paint's alpha is the **detail mask**: 0 shows the detail (on the body,
  metal flake) fully, 255 none. Kunos' own skins fit: stickers 255, the MX-5's
  body 0, the all-livery SLS 255.
- `txMaps` channels scale specular (R), gloss, i.e. the specular exponent
  (G), and reflection (B). A skin overrides it by bringing a file of that
  name.

So the editor writes, per pixel, from the finish mask the page sends:

| Finish | Paint alpha | `_MAP` |
|---|---|---|
| As the base skin (default) | the base's most common alpha | as the base |
| Gloss | 255 (no flake) | as the base |
| Metallic | 0 (full flake) | as the base |
| Matte | 255 | R x0.25, G x0.3, B x0.1, only under matte layers |

The `_MAP` copy is written only when some layer is matte, from the base
skin's copy or the kn5's own, under the model's spelling of its name. The 3D
view shows matte as rough and metallic as metal; the game's look is still to
be checked (see "Needs a live check").

**DXT5.** Kunos ship 320 `Skin_00.dds` paints as DXT5 (e.g.
`ks_alfa_romeo_155_v6`) and 4,228 DXT5 textures in Kunos skin folders all
told, so AC loads it: **Compress (DXT5)** is on by default. It is a quarter of
the size (an MX-5 paint: ~5.6 MB instead of 22 MB with mips). Colour is 5:6:5
with four shades per 4x4 block, so very small text is a little soft; turn it
off for the uncompressed A8R8G8B8 writer.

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

**Skins coloured by the detail texture (laptrace#322).** Most Kunos paint
materials (`ksPerPixelMultiMap*`, `useDetail = 1`) multiply the paint by a
detail texture tiled `detailUVMultiplier` times, where the paint's alpha lets
it through: `colour = paint * lerp(detail, 1, paint.a)`. Many cars colour
their skins there: every `ks_bmw_m4` skin ships its own `metal_detail.dds`
tinted like the paint (austin yellow is about RGB 168,155,49) over a near
white `Skin_00` with alpha 0-90. A livery that copied the base's file came out
tinted (a white/pink livery on Austin yellow was yellow/orange in the game).

So the installer (`crates/server/src/liverydetail.rs`) reads the paint's
materials from the kn5 and, for each detail texture that some Kunos skin of
the car brings its own copy of (and that is not a material's look: carbon,
plastic, rubber, rim...), checks the copy the base wears. If it is coloured or
dark (a channel mean under 200, or channels more than 24 apart) the livery
gets a neutral one: same size, same DXT5-or-not, same alpha, grey from its
brightness scaled to a mean of 240. A near-white base detail (the MX-5 Cup's
white cups, the M4's Alpinweiss) is copied as before; a detail only the kn5
has (the M4's black carbon roof) is left alone. The 3D view multiplies the
same detail in (`web/src/liverydetail.ts`), with the weight the server's
alpha gives, so a wrong colour shows before installing.

On one AC install 114 of 246 readable cars (74 Kunos) have bases that would
tint a livery; `cargo test -p laptrace-server liverydetail::tests::survey
-- --ignored --nocapture` with `LAPTRACE_AC_ROOT` set lists them.

## The AC editor (`#/livery`)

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
  **Picture**: decals, placed in texture space and painted through the car.
  - The point under a decal's centre gives it a plane on the car. Every
    paint triangle is coloured by where it lands on that plane, so a decal
    across a seam carries on over the next island: "LAPTRACE" across the
    MX-5's bonnet (two islands, one mirrored) reads whole. Surfaces facing
    away or off the plane are left alone.
  - While a decal is dragged it is drawn flat in the texture (fast), and
    painted through the car again when let go.
  - Seam bleed: texels outside the islands copy the nearest island texel,
    out to 1/64 of the texture (32 px at 2048, at least 8, at most 64), so
    the game's smaller mip levels, which average 2, 4, 8 ... texels, still
    find island colour at an edge rather than the background. It is applied
    to the whole paint after every layer type (decals, stripes, bands, base
    fills, brush strokes, pictures, an imported paint) and to the finish mask
    sent with the install, so the shine does not stop short of the edge
    either.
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
- Numbers and text pick a font: Russo One, Racing Sans One, Audiowide,
  Bebas Neue or Orbitron (all SIL OFL 1.1, unmodified, in
  `web/public/fonts` with their licences, listed in NOTICE).
- Pictures are the user's own PNG/JPEG/WebP/SVG, kept to 2048 px. No logos,
  marks or art ship with laptrace.
- **Finish** per layer and for the base: as the base skin, gloss, matte or
  metallic (see "Finish" above).

**Phase 4: better painting**

- **Both sides** (any decal): "Both sides, readable" or "Both sides,
  mirrored" paints the layer a second time on the other side of the car,
  from its plane mirrored across the car's centre plane (x at the middle of
  the paint's extent). One layer then puts the number on both doors, or a
  shape on both halves of the bonnet. Mirrored is the exact reflection (an
  arrow pointing forwards points forwards on both sides); readable also
  flips the picture, so text reads left to right from outside on each side.
  A decal across the centre line overlaps its twin: keep it to one side.
- **Number plates**: "+ Number plate" adds a number on a roundel; the Plate
  setting makes it a rounded square or an endurance plate (a band in a class
  colour along the top, with quick colour chips). The number keeps its
  proportions inside the plate; plate colour, number colour, outline and
  font are separate.
- **Fills**: a shape or circle can be solid, a gradient (2 or 3 stops, at an
  angle), a radial gradient or a pattern (chequer, hex, carbon, pinstripe;
  cell size as a share of the shape's height). The **base** takes the same
  choices, painted in the car's space by the GPU pass, so they run across
  the panels: a gradient from front to back (0°) or bottom to top (90°), a
  radial one from the car's middle out, or a pattern laid on the plane each
  panel faces most (sides, top, front/back), cell size in centimetres.
- **Brush**: "+ Brush" adds a brush layer; with it selected the pointer
  paints the 3D car (Turn the car switches back to orbiting). Size (cm),
  hardness, colour, eraser (takes this layer's paint away) and both sides
  (each stroke also painted mirrored). A stroke is stored as its dabs
  (points on the car with their normals, 0.1 mm), not pixels, and painted
  by distance on the car, so it crosses UV seams, undo takes one stroke
  back, and it reopens from the installed skin. Dabs only reach surfaces
  facing the same way, not the panel behind.
- **Views**: ¾, Side, Other side, Top and Front buttons under the 3D car.

**Templates (phase 5)**

- **Template PNG**: the UV layout's edges over the base skin's shading, at
  the paint's size, to paint in Photoshop or GIMP.
- **Import paint PNG**: a finished paint at that layout becomes the bottom
  layer ("Imported paint", resized to the texture if it is not), and the
  other layers still go over it.
- **Save paint PNG**: the paint as it is now.

**Install skin** writes `skins/lt_<name>/`. The folder is always new:

- If the name exists, it becomes `_2`, `_3`, and so on.
- It is written to a hidden temp folder and renamed in one step.
- An existing skin is never written to.

It contains:

- the base skin's other files (glass, plates, MAP textures, skin.ini)
- the paint as a DDS (DXT5, or uncompressed with **Compress** off) under the
  model's own spelling of the texture name
- a neutral copy of a tinted detail texture, where the car needs one (above)
- `ui_skin.json`
- `preview.jpg`, rendered from the 3D view at 1020x574
- `livery.png`, a 48x48 badge
- `laptrace-livery.json`, which marks the skin as ours and keeps the layers,
  so the livery can be reopened later

It then appears in the AC launcher's skin strip. The launcher re-reads the
car list on the next call, and the Drive panel links to the editor ("Paint a
livery").

**Your skins (phase 3).** A skin is ours when its folder is `lt_*`, a real
folder (not a link) and holds `laptrace-livery.json`. Every other skin,
including an `lt_*` one without the marker, is refused before anything is
read or written.

- **Open** loads its layers (and pictures) back into the editor. Undo brings
  back what was there.
- **Update** writes over that skin. The new one is written to a hidden
  folder first; the old one is then moved to laptrace's own data folder,
  `livery-backups/<car>/<id>-<ms>/` beside the database (never inside the
  game), and put back if the final rename fails. The newest 5 per skin are
  kept. **Install as new** still makes a new folder.
- **Duplicate** copies it to a new `lt_` folder under a new name. To put a
  livery on another base skin of the same car, open it, change "Start from
  skin" and install it as new.
- **Delete** moves it to the backups too: nothing is erased.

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
  - install round-trip and alpha, uncompressed and DXT5 (the default)
  - the finish mask: alpha per finish, the matte `_MAP` copy, the base's map
    untouched
  - never overwriting, with a second install going to `_2`
  - update over our own skin with a backup, kept to 5; duplicate; delete to
    the backups
  - refusal for every skin not ours (a Kunos-style skin, an `lt_` folder
    without the marker, an `lt_` link to a real skin, `..`), with every file
    of those skins hashed before and after and found unchanged
  - refusal of bad names, paths and textures
- The ignored test `real_car_copy` copies a real car folder to a temp dir,
  installs into the copy and reads it back. It was run for
  `ks_mazda_mx5_cup`, `ks_porsche_911_gt3_r_2016` and `mercedes_sls_gt3`.

  ```sh
  LAPTRACE_LIVERY_CAR=<ac>/content/cars/<car> cargo test -p laptrace-server real_car_copy -- --ignored --nocapture
  ```

- Web tests (`livery.test.ts`) cover the layer maths, handles, placing
  orientation, stripe and band rules, undo, storage, the LVM1 mesh and LVI1
  upload formats, and folder names. `liverydecal.test.ts` paints a decal
  across a bonnet cut into two islands (one mirrored) on the CPU, with the
  same maths as the GPU pass, and checks the text carries on over the second
  island in the right order; plus the seam bleed, the finish mask and LVI2,
  and the mirrored pairs (frame, readable vs mirrored, the twin on the other
  island). `liverybrush.test.ts` paints dabs on the same bonnet: radius,
  not the panel behind, across the seam, symmetric, eraser, dab spacing.
  `liveryfill.test.ts` covers the patterns, ramps, the base fill in car
  space, fonts, plates and a project with every phase-4 layer type surviving
  save, undo and reopen.

## ACC (`#/livery/acc`)

Assetto Corsa Competizione takes custom liveries as pictures, so the
editor's layers have a second home there. Code: `crates/server/src/accliv.rs`
and `web/src/accliv.ts` (tests beside each); reached from the AC car picker
("ACC liveries").

**What ACC reads**, from its Documents folder in the Proton prefix:

```
Customs/
  Cars/<file>.json            one custom car: model, colours, materials, number, rims, customSkinName
  Liveries/<customSkinName>/
    decals.png  sponsors.png  RGBA pictures in the car's UV layout, over the base colours
    decals.json sponsors.json their material
```

Verified (read-only):

- **The car file.** A custom car ACC wrote (copied to
  `crates/server/testdata/acc/customs/car.real.json`) is UTF-16LE without a
  BOM, 4-space indent, LF, no final newline, 30 keys in a fixed order
  (`carGuid` ... `bannerTemplateKey`). The writer reproduces it byte for
  byte (test `car_json_is_byte_for_byte_acc_s_own`); its defaults are that
  file's values.
- **ACC's exe** holds `decals.png`, `decals.json`, `sponsors.png` and
  `sponsors.json` side by side, `customSkinName`, the material parameters
  `Stickers{BaseRoughness,ClearCoat,ClearCoatRoughness,Metallic}` (and
  `Stickers2*`), and an image loader that resizes the picture, makes mips and
  saves a BC7 `.dds` cache beside it. Hence: an update deletes every `.dds` in
  our folder, or ACC would keep showing the old picture.
- The car list and `carModelType` numbers are `acclaunch.rs`'s.

Not verified, the editor's defaults:

- **Material files** are written as `{"baseRoughness", "clearCoat",
  "clearCoatRoughness", "metallic"}` (the exe's parameter names in the lower
  camel case its JSON uses), UTF-8. Gloss/Satin/Matte/Metallic presets are
  approximate.
- **Material types** 0-6 = Glossy, Matte, Satin, Satin metallic, Metallic,
  Chrome, Clear chrome come from community livery guides; ACC's lists live in
  the encrypted pak.
- **Colour ids**: ACC's palette is in the pak too, so the editor takes ACC's
  numbers (as shown in its livery menu) and lets you pick a preview swatch
  per colour; it does not map ids to RGB.
- **Picture size**: 2048x2048 by default, 4096 optional; the server accepts
  square 1024/2048/4096.

**The page.** Pick the car; set name, number, design (`skinTemplateKey`),
colours 1-3 with their material, rims, nationality, endurance kit. Layers are
the AC editor's decals drawn flat in UV space (stripe, shape and circle with
gradient/pattern fills, number, number plate, text, your own picture), each
on decals.png or sponsors.png (sponsors are drawn on top), with handles,
undo and arrow-key nudging. "Save decals.png / sponsors.png" exports them.

**No 3D view and no UV layout**: ACC's car models are encrypted in its pak
and are never decrypted. Instead, **Import template** takes the car's
official Kunos ACC livery template (exported from the PSD as PNG/JPEG) as a
guide layer, kept per car in laptrace's data folder
(`acc-templates/<carModel>.png`), never installed, never in the repo.

**Install** writes `Customs/Liveries/lt_<name>/` (pictures, material files,
`laptrace-acc-livery.json` with the project) and a new
`Customs/Cars/lt_<name>.json` whose `customSkinName` is the folder. As for AC
skins: always a new name (`_2`, ...), written hidden then renamed; only `lt_`
folders holding the marker, and the `lt_*.json` car file the marker names,
are ever updated, reopened or deleted. **Update** and **Delete** move the old
folder (DDS caches included) and a copy of its car file to
`livery-backups/acc/` beside the database.

**Needs a live check (laptrace#177)**: install one ACC livery, pick it in
ACC's car selection (custom cars), drive out: the pictures sit where the
template says, decals under sponsors, the colours and number as set, and the
finish looks like the preset. Then Update it and check ACC shows the new
pictures (the DDS caches were removed).

## EVO (`#/livery/evo`)

Built after the 2026-12-04 experiment (phase 6): EVO liveries are colours,
finish values and a race number, no pictures. EVO's paint shop saves each car
as a plain-protobuf file,
`Saved Games/ACE/ProfileData/<profile>/OpenData/SavedCars/<car>_<guid>.carfinalstatewithconsumable`,
and laptrace edits **existing** ones in place (`crates/server/src/evoliv.rs`,
`web/src/evoliv.ts`). Field map (build 25170311):

- `2` car: `1` .car path, `2` .actor path, `10` body, `20` rims, `30` parts,
  `52` the saved car's GUID as 2 x u64, `70` a float (unknown), `74` race number
  (absent = none).
- `10`/`20` hold material entries `3`/`4` = `{1 name, 2 {1 .material, 2|3|4 channel}}`,
  then `100` the visual GUID (also the thumbnail's file name) and `101` the same
  GUID as 2 x u64 (not a content hash, so edits do not invalidate it).
- A channel is `{1 {1 R, 2 G, 3 B}, 2..6 floats, 10 preset colour path, 20 {}}`.
  Zero floats are omitted, as protobuf does.
- **Colours are linear**: the 296's green G = 0.787412 is sRGB 0.9, the default
  grey 0.005981 is sRGB 0.07 (both within one ulp). The page shows sRGB.
- **Finish values 2..6: meaning unknown.** The 296 plain paint wrote 3 = 0.3,
  4 = 0.6; the Abarth 2 = 0.8, 3 = 0.48, 4 = 0.5, 5 = 0.28, 6 = 0.3. Shown as
  "finish N"; only values already in the file can be changed.
- Channels with a preset colour (field 10: rims, glass, calipers) are read only.
- Thumbnails: `Saved Games/ACE/SavedCars/Thumbnails/<visual guid>.texture(mips)`,
  plain RGBA8 512 x 512 (format 3), decoded by `evoimages`. They are not
  redrawn by laptrace, so they show the paint from EVO's last save.

Writing: every level touched must re-encode byte-exact first (`pb::exact`);
unchanged values keep their bytes; a new value is inserted where protobuf
would put it. Save refuses while any process names `AssettoCorsaEVO.exe`,
copies the file to `<data dir>/evoliv-backups/<ms>/<profile>/<file>`, then
writes via a temp file + rename. Never touched: `guid_map.carhashguid`,
`garage.drivergarage`, the thumbnails, or any other file; new saved cars are
never created.

**Live check:** with EVO closed, change the 296's colour and number in
laptrace, start EVO, and check the garage and the car on track.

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
4. Finish (phase 2): on the MX-5 Cup, a white base set to Gloss with three
   rectangles on the doors, one Gloss, one Matte, one Metallic. Install it
   (DXT5 on) and look at the doors in sunlight in the showroom or on track:
   - the matte one should have no sharp reflection
   - the metallic one should show flake up close
   - the gloss one should look like the base
   - nothing else on the car (plastics, rubber) changed
   If matte and gloss swap or nothing changes, the alpha/`_MAP` reading
   above is wrong for this car: note which, and the table gets fixed.
5. DXT5: the same skin, compared with "Compress" off: no visible blocks on
   the number and text at normal viewing distance.
6. Update and delete: update that skin, check the launcher shows the new
   preview, then delete it and check it left the launcher (and is in
   `~/.local/share/laptrace/livery-backups/`).
7. Phase 4 on the MX-5 Cup: a number plate set to "Both sides, readable" on
   one door, a pattern on the base, and a symmetric brush stroke over the
   bonnet seam. In the showroom: the number reads the right way on both
   doors, the brush stroke and the base carry over the bonnet's centre seam,
   and no thin line of another colour shows along any panel edge, close up
   or from a distance (the mip levels).
8. Detail tint (laptrace#322): on the M4 open a white/pink livery (base Austin
   yellow) and press Update. In AC it should be white and pink, not yellow and
   orange, with the flake still showing. Then one MX-5 Cup livery on a red
   cup base: the colours as painted.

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
| 1 | AC prototype: car pick, 3D + UV views, base colour, projected stripes/bands, shapes, number, text, pictures, tap-to-place with auto-orient, undo, browser save, install as a new skin, launcher link. kn5 + DDS readers/writer. | done |
| 2 | Finish per layer (gloss/matte/metallic to the alpha and a `_MAP` copy), DXT5 by default, texture picker; decals painted through the car across UV seams, with seam bleed. | built; live check in AC (above) open |
| 3 | Reopen an installed livery from `laptrace-livery.json`, update **our own** skins only (with a backup), delete ours (to the backups), duplicate. | done |
| 4 | Better painting: mirrored decal pairs (both doors from one layer, using the model's symmetry), number roundels/plates as a preset, gradient and pattern fills, more OFL fonts, seam bleed for the mip levels, a free-hand brush on the 3D model. | built; live check in AC (above) open |
| 5 | Templates: export the UV layout + shading as PNG; import a finished PNG as the paint. | done |
| ACC | Flat editor for decals.png / sponsors.png and the custom car file (above). | built; live check in ACC open |
| 6 | EVO, after the experiment above: if the garage route holds, an EVO tab that sets per-channel colours and number decals on a car (the in-game editor's own model); if external liveries take plain textures, a writer for `ExternalLiveries/*.json` + textures on the "99" presets. Never written while EVO runs; backups as `evolaunch` does. | 2–5 days, after a 1-hour live experiment |

Not planned: encrypted/obfuscated kn5 mods; distributing any brand logos or
sponsor marks; copying the look or workflow of other livery apps.
