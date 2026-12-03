# Bass shakers

laptrace has a built-in bass-shaker synthesizer. It listens to the game's live telemetry, makes the vibration for gear shifts, road bumps, kerbs, wheel slip, lock-ups, ABS, traction control, impacts and the engine, and plays it as sound through an audio device that drives your shakers (tactile transducers on the pedals, the seat or the frame of your cockpit). It does the job of SimHub's ShakeIt, so you do not need SimHub for this. It is off until you switch it on.

On this page:

- [Getting started](#getting-started)
- [The main switches](#the-main-switches)
- [Output: device and channels](#output-device-and-channels)
- [Effects](#effects)
- [Profiles per car](#profiles-per-car)
- [Status messages](#status-messages)
- [Games, Linux and Windows](#games-linux-and-windows)

![The Bass shakers page: master switches and volume, the effects table with strength, tone and front/rear balance, the per-car profile panel and the output device](../images/guide/shaker.webp)

*The Bass shakers page with shakers off: effects on the left, profile and output on the right.*

## Getting started

**Open it.** **Car → Shaker**, or `#/shaker`. Everything saves as soon as you change it, and you can set it all up without a game running.

1. In the **Output** panel, pick your audio device in **Device**. This is the sound card, USB interface or amp your shakers are connected to. Choose it yourself: the factory device name is not the same on any two PCs, so until you do, the box may show a name followed by "(not found)".
2. Check which shaker is on which output channel (see [Output](#output-device-and-channels)). The default is two channels: left = **Front (pedals)**, right = **Rear (seat)**.
3. Press **Test** next to a channel. It plays a tone for about a second on that position, so you can check the wiring.
4. Tick **Shakers on**. Volume starts at 35 %.
5. Press **Test** on each effect to feel it, then drive and adjust.

**Tips and limits.** Shakers are off by default on purpose. If SimHub's ShakeIt is also driving the same output, both would play at once and double every effect, so switch one of them off.

## The main switches

The panel across the top has:

- **Shakers on**: the master switch. When it is off, the audio device is never opened.
- **Mute**: silences the output without losing your settings.
- **Volume**: 0 to 100 %.
- A **level meter** for each output channel (for example "Left · Front (pedals)"). The meters move only while a game is live.

## Output: device and channels

**What it is.** Which audio device plays the shakers, and which shaker sits where.

**Use it.** In the **Output** panel:

- **Device**: your audio outputs. A device that is not plain stereo shows its channel count ("· 6 ch"). A saved device that is no longer there shows "<name> (not found)".
- One row per **channel** with a position list: **Front (pedals)**, **Rear (seat)**, **Front left**, **Front right**, **Rear left**, **Rear right** or **Not used**, and a **Test** button that plays a tone on that position.
- **Add a channel** appears when the device has more channels than you have set up (up to eight).
- **Same signal on every channel**: tick this for an amp that adds its two inputs together into one shaker.

**Tips and limits.** The output settings (on or off, mute, device and channels) are shared by every car, even when a car has its own profile.

## Effects

**What it is.** The table of nine effects. Each one is computed per wheel from telemetry, then sent to the channels by position.

**Use it.** Every row has a tick box to turn the effect on or off, and three sliders:

- **Strength**: 0 to 100 %.
- **Tone**: the pitch in Hz, from 20 to 80. For the engine it is the tone at idle, rising with rpm.
- **Front / rear**: how much goes to the front and how much to the rear, from R to F. The readout says "Front only", "Rear only", "Front + rear", "More front (rear 60%)" and so on.

Each row also has a **Test** button and a **Now** meter that shows the effect's strength while you drive.

| Effect | What it does | Default |
|---|---|---|
| Engine | Tone rising with rpm, stronger on throttle | off, 20 %, 34 Hz, rear |
| Gear shift | Short kick when a gear goes in | on, 100 %, 44 Hz |
| Road bumps | Suspension movement at each wheel | on, 90 %, 50 Hz |
| Kerbs | Fast suspension buzz on one side of the car, pulsed at a rate that follows speed | on, 90 %, 36 Hz |
| Wheel slip | Wheels sliding or spinning, off the brakes | on, 50 %, 50 Hz |
| Lock-up | Wheels sliding under braking | on, 50 %, 50 Hz, leaning to the front |
| ABS | Pulses while ABS works | on, 100 %, 44 Hz |
| Traction control | Pulses while TC cuts in | off, 100 %, 44 Hz |
| Impacts | Sudden jolts: contact, hitting a wall | on, 100 %, 50 Hz |

The link **Reset effects to the SimHub profile** puts every effect back to these values. The factory values were taken from a SimHub ShakeIt profile, and the page says thresholds still need tuning by feel, so expect to adjust them.

**Tips and limits.** The road bump and wheel slip effects fade out below about 20 km/h, so there is no rumble in the pits. The **Test** buttons work with no game running.

## Profiles per car

**What it is.** A saved tuning (volume and effects) for one car in one game, so the Mazda can feel different from the GT3 car. When that car is loaded, laptrace plays its profile by itself. Any car without a profile plays the default.

**Use it.** The **Profile** panel says what is playing: "Playing the profile for <Car · Game>", "Playing the default (no profile for <car>)" or "Playing the default (no car loaded yet)".

- **Save for this car** keeps the current volume and effects for the loaded car. It then reads **Saved for this car**. It is disabled until a car is loaded in the game ("Load a car in the game first").
- Saved profiles are listed with a **playing** badge on the active one and a **Delete** button (it asks first).
- With a profile active, volume and effect changes save to that car. Without one, they save to the default used by every car without a profile.

## Status messages

The chip at the top right of the page shows the state:

- **Off**: shakers are switched off.
- **Ready · <device>**: the device is open and waiting. **Driving · <device>** while you are on track, with " · muted" added when muted.
- **Waiting for the car to be on track**: shakers are on, nothing is playing yet.
- **Can't play: <reason>**: the device could not be opened.
- **Server not reachable**: the page lost the server.

If a test button answers "Shakers are off on this server (a test server, or LAPTRACE_SHAKER=off).", the server was started with shakers disabled.

## Games, Linux and Windows

- **Games.** Assetto Corsa, Assetto Corsa Competizione, Assetto Corsa EVO and AC Rally all feed it. ACC, EVO and Rally use the game's own kerb, slip and ABS signals. AC has none, so laptrace infers kerbs from one-sided suspension buzz, and ABS and traction control from wheel slip. ACC and AC Rally are not yet checked in a live session, so treat the shakers there as untested.
- **When it plays.** Sound only plays while the game is live and the car is on track, with telemetry newer than 0.3 seconds. The audio device is opened when needed and released after 30 seconds of quiet. If it disappears (amp switched off, USB unplugged) laptrace tries to reopen it 10 seconds later.
- **Linux.** Output goes through PipeWire: `pactl` lists the devices and `pw-cat` plays to the one you chose, never to the system default.
- **Windows.** Output goes through WASAPI at 48 kHz. Each device is stored by a stable id and shown by its friendly name. This was added with the Windows port and tested under Wine, not yet on a Windows PC with the games, so check it with the **Test** buttons before a drive. Details: [Windows audio](../windows-audio.md).
- **Test servers.** Shakers follow telemetry from any running server. If you run a second copy of laptrace to test something, start it with `LAPTRACE_SHAKER=off`, or it could drive your real shakers. Shakers play by default only on the normal server (port 8420).

See also: [Live pages](live.md), [Settings and system](settings-and-system.md), [Windows audio](../windows-audio.md), [Linux setup](../linux.md), [Troubleshooting](troubleshooting.md), [Guide index](README.md).
