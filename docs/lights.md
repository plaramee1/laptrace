# Lights (WLED)

laptrace can drive LED strips and matrices on a [WLED](https://kno.wled.ge/) controller from the live telemetry: shift lights, flags, the pit limiter, the gear, and ambient light. Set it up on the **Lights** page (Car › Lights, `#/lights`); Settings keeps only the on/off switch and a link.

## How it works

- **Controllers:** one or more WLED controllers, each with its own address and protocol (a strip and panels may sit on different ESP32s). Each segment picks its controller; every controller has its own LED numbering from 0. "Check address" resolves the name (UDP has no handshake, so the LEDs lighting is the real check).
- laptrace renders one frame per controller, 30–60 times a second, and sends it over UDP: **DDP** (port 4048, the default) or WLED's own **DRGB/DNRGB** (port 21324, needs "UDP realtime" in WLED's sync settings). Frames over 480 LEDs go out as several DDP packets.
- Nothing is sent while the switch is off. When you switch it off, laptrace sends one black frame. When packets stop (laptrace closed), WLED goes back to its own state after its realtime timeout of about 2 s, so set WLED's default preset to "off" if you want the LEDs dark then.
- Only the server on the default port (8420) sends. A test server needs `LAPTRACE_LIGHTS=on` to send.

## The layout

Describe how your LEDs are chained as a list of **segments**. Each one is either:

- a **strip**: a first LED and a number of LEDs. "From the far end" makes a bar fill from the last LED.
- a **matrix**: a first LED and a size (width × height, as you see it), plus its wiring: zig-zag rows (serpentine), turned 0/90/180/270° clockwise, mirrored. laptrace does the 2D mapping, so leave WLED's 2D matrix setup off and give WLED the plain LED count.

Segments can be added, removed and reordered; the page draws each controller's chain (segments and unused gaps), shows the total LED count and refuses overlaps.

Each segment also has a job, and that job's options (every segment also has its own brightness, on top of the global cap):

| Job | Shows |
|---|---|
| Shift lights | A bar filling towards the car's limiter. Options: its own rpm window (start / flash % of the limiter, else the page's), colour stops, fill from the start / centre out / both ends in, limiter flash colour. It also shows the flag when no segment has the Flags job, and the pit limiter when none has the Pit limiter job. |
| Flags | The flag shown to you: yellow, blue, white, green, red, chequered, black, black/white, orange disc. Options: which flags it shows, each flag's colour, blink. Dark when there is no flag. |
| Pit limiter | Shows while the pit limiter is on. Options: colour, blink period (0 = steady). |
| Gear | A digit on a matrix (5×7 or 3×5, clipped on smaller panels); on a strip, one LED per gear. Options: colour, font; it turns red near the limiter and flashes at it. |
| Ambient | Options: mode — auto (slow drift with no game, flag colour while driving), fixed colour, colour moving round the lap, by speed, by throttle/brake — colour and level. Flashes purple on a personal best. |
| Off | Kept dark. |

Flags come from AC, ACC and AC EVO. AC Rally publishes none, so it only gets shift lights.

The default layout is one 16-LED strip as shift lights, which then shows flags and the pit limiter too. Segments may leave gaps; overlapping segments, and anything past LED 4095, are refused.

**Simulated lap** (no game needed) plays 20 s of fake telemetry twice to the real LEDs and the preview: rpm through six gears to the limiter, a yellow then a blue flag, the pit limiter, a chequered flag on a personal best. **Stop test** ends it. Tests play even with the switch off (only to controllers with an address).

**Test pattern** shows, on every matrix, red at the top-left corner, green along the top row and blue down the left column. The second matrix adds a red dot down the diagonal, the third two, and so on. If a panel looks different, change its turn, mirror or zig-zag setting until it matches the preview.

## Examples

A shift bar with a separate flag light (one WLED output, 16 + 8 LEDs):

```json
"segments": [
  { "name": "Shift bar", "kind": "strip",  "start": 0,  "length": 16, "role": "shift" },
  { "name": "Flag",      "kind": "strip",  "start": 16, "length": 8,  "role": "flags" }
]
```

A 300-LED ambient strip behind the screen, then two chained 8×8 panels (strip on one WLED output, panels on another; WLED numbers the LEDs across outputs in order). This is the **Example** preset on the Lights page:

```json
"segments": [
  { "name": "Ambient strip", "kind": "strip",  "start": 0,   "length": 300, "role": "ambient" },
  { "name": "Flag panel",    "kind": "matrix", "start": 300, "width": 8, "height": 8, "serpentine": true, "role": "flags" },
  { "name": "Shift panel",   "kind": "matrix", "start": 364, "width": 8, "height": 8, "serpentine": true, "role": "shift" }
]
```

A 32×8 panel as a wide shift bar, with an 8×8 panel next to it for the gear:

```json
"segments": [
  { "kind": "matrix", "start": 0,   "width": 32, "height": 8, "serpentine": true, "role": "shift" },
  { "kind": "matrix", "start": 256, "width": 8,  "height": 8, "serpentine": true, "role": "gear" }
]
```

The same with the panels on a second controller: add a controller, set the panels' controller to it and start them at LED 0 and 64.

The config is stored in the `settings` table under `lights` (`GET /api/lights`, `PUT /api/lights/config`, `POST /api/lights/test?kind=pattern|lap|stop`, `POST /api/lights/check`, `GET /api/lights/frame`). A save applies at the next frame, no restart. Configs saved by earlier drafts (one address; fixed strip plus `matrix_a`/`matrix_b`) are converted when they load.
