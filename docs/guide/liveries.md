# Liveries you paint yourself (AC, ACC and EVO)

Paint a car in the browser and install it as a new skin. Layers, undo, your own pictures. Nothing the game shipped is changed. Neither editor has been fully checked in the game yet.

For picking EVO's own liveries, see [Launchers and mods](launchers-and-mods.md#livery-picker-evo). EVO cars you saved in its paint shop can be recoloured here (below). There is no editor for AC Rally.

## On this page

- [Assetto Corsa](#assetto-corsa)
- [ACC](#acc)
- [EVO](#evo)

## Assetto Corsa

**Open it.** **Car → Livery editor** (`#/livery`), or **Paint a livery** on the AC launch page. Pick a car. Cars that come with the game are listed first; some protected mod cars cannot be opened.

**What you see.** The car in 3D and, beside it, the flat paint texture. On a phone you see one at a time.

**Layers.**

- **Base**: a colour, gradient or pattern. You can fade in the original paint and its shading.
- **Stripes** and **side band**, running across the whole car.
- **Shapes**, **circles**, **numbers**, **number plates** (roundel, rounded square, endurance), **text** and **your own pictures**.
- **Brush**: paint straight on the 3D car, with size, hardness, eraser and both sides. **Turn the car** to orbit between strokes.
- **Both sides**: one layer on both doors, readable or mirrored.
- **Finish** per layer: as the base skin, gloss, matte or metallic.

**Place things.** Drag, scale and turn them on the flat view, or tap the car to drop the selected one there. Decals carry across panel gaps. Cmd/Ctrl+Z undoes. Your project is kept in the browser, per car.

**Install.** **Install skin** writes a new skin folder, `skins/lt_<name>/`. It then shows in the AC launcher's skin strip. Under your skins you can **Open**, **Update**, **Duplicate** and **Delete** the ones laptrace made. Replaced and deleted skins go to laptrace's backups. **Compress (DXT5)** is on by default; turn it off if very small text looks soft.

**Colours.** Some cars colour their skins with a second "detail" texture. laptrace swaps a tinted one for a neutral one, so your colours come out as painted. A skin installed before this that came out tinted: open it and press **Update**.

**Other tools.** **Template PNG** saves the layout to paint in another program. **Import paint PNG** puts a finished paint under your layers. **Save paint PNG** exports it. If the paint lands in the wrong place, pick another **Paint texture** under Base.

## ACC

**Open it.** **ACC liveries** at the top of the Livery editor page (`#/livery/acc`).

**What is different.** ACC's car models cannot be read, so there is **no 3D view**. You paint flat, on two pictures: **decals** and **sponsors** (sponsors go on top). **Import template** loads Kunos's official livery template for the car (export it as a PNG first) as a guide. The guide is never installed.

**Set the car.** Name, race number, team, design, colours and rims, their material, nationality and endurance kit. Colours are **ACC's own colour numbers**: copy them from ACC's livery menu. The swatch is only a preview.

**Layers.** Stripe, shape, circle, number, number plate, text and your own picture. Each goes on decals or sponsors. Pick a finish for each of the two pictures, and 2048 or 4096 pixels. You can also save either PNG.

**Install.** **Install as new** writes a new `lt_<name>` livery and a new custom car into ACC's Documents folder. In ACC pick it among your custom cars. **Update** and **Delete** only touch what laptrace made, and keep a backup. If ACC is running, pick the car again to see the change.

**Not yet confirmed in the game.** The finishes and the material names are laptrace's best reading. Check them in the showroom.

## EVO

**Open it.** **EVO liveries** at the top of the Livery editor page (`#/livery/evo`).

**What it edits.** EVO keeps no pictures for a livery, only values. laptrace lists the cars you saved in EVO's paint shop (with EVO's own picture) and changes their **colours**, **finish values** and **race number**. Preset colours (rims, glass, calipers) are shown but not changed. What the finish values do is not known yet: change them only to experiment.

**Save.** Close EVO first; laptrace refuses while it runs. The old file is backed up to laptrace's data folder (`evoliv-backups`), then the saved car is changed in place. New saved cars are never created: save a car in EVO's paint shop once to make it show up. The picture only updates when you save the car in EVO again.

**Not yet confirmed in the game.** Check the garage and the car on track after a change.

More detail: [../livery-editor.md](../livery-editor.md).
