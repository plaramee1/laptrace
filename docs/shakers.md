# Bass shakers

laptrace drives bass shakers (tactile transducers) from the live telemetry of AC, ACC, AC EVO and AC Rally: engine, gear shifts, road bumps, kerbs, wheel slip, lock-ups, ABS, traction control and impacts. It replaces SimHub's ShakeIt; don't run both on the same output, or every effect plays twice.

Set it up on the **Shakers** page (Car › Shakers, `#/shaker`). Settings keeps only the on/off switch and a link. Every change saves as you make it and plays on the next 5 ms block — no restart.

## Outputs and shakers (the same for every car)

**Outputs** are the audio devices the shakers are wired to: pick each from the device list (PipeWire sinks on Linux, WASAPI endpoints on Windows; **Refresh devices** re-reads it), set how many channels to open, and **Check** opens it for a moment and closes it again. Add as many as you have — for example a USB amp for the seat and the motherboard's output for the pedals. A fresh install has one output with no device chosen, so nothing plays until you pick one.

**Shakers** each have:

| Setting | What it does |
|---|---|
| Output + channel | Where it is wired. Two shakers on one channel add up (limited to full scale). |
| Sits at | Which wheels it feels: pedals (front axle), seat or seat back (rear axle), one corner (front-left … rear-right), or everything (all four, for a single shaker or an amp that sums its inputs). Per-corner effects (road, kerbs, slip, lock-up) play the strongest wheel of that set. |
| Gain | 0–100 %, after the master volume. |
| Low cut / high cut | A 2nd-order high-pass / low-pass in Hz (0 = off) — e.g. a low cut at 25 Hz to keep a small shaker from bottoming out. |
| Polarity flipped | Inverts the signal (two shakers on one plate pushing against each other). |
| Plays | Per effect: on/off, and a % to play it weaker on this shaker — e.g. the seat gets road and impacts but not ABS. |

The page offers three starting layouts: **Two shakers: pedals + seat** (the default), **One shaker for everything**, **Four corners**. A preset replaces the shakers and keeps the first output's device.

## Effects (per car)

Each effect has an on/off, a strength and a tone (Hz; the engine tone rises 40 Hz from idle to the limiter). The defaults come from SimHub's ShakeIt default profile. **Save for this car** keeps the volume and effects as a profile for the car loaded in the game; when that car is live its profile plays, any other car plays the default. Outputs and shakers are hardware, so they are shared by every car.

## Test

- **Identify** (per shaker): a 2 s sweep from 25 to 80 Hz on that shaker alone, to find which is which.
- **Play once** (per effect): the effect for about a second, routed exactly as set (so a shaker with the effect switched off stays still).
- **Simulated lap**: 20 s of fake telemetry through the real effect analyzer and outputs — the engine through the gears with shift kicks over a bumpy road, a kerb on the left, hard braking with ABS, a lock-up, wheelspin, an impact. **Stop** ends any test.
- A live level meter per shaker, and per effect in the Effects table.

Tests need the shakers on and not muted. Only the server on the default port opens audio devices; a test server (or `LAPTRACE_SHAKER=off`) never does.

## Example

A USB amp under the seat (stereo: seat and seat back) and the motherboard's front-panel output driving the pedal shaker, which skips the engine and kerbs and has a low cut. Device names come from the device list on your machine:

```json
{
  "enabled": true, "muted": false, "master": 35,
  "outputs": [
    { "name": "USB amp",     "device": "<your USB amp from the list>", "channels": 2 },
    { "name": "Motherboard", "device": "<your onboard output>",        "channels": 2 }
  ],
  "shakers": [
    { "name": "Seat",      "output": 0, "channel": 0, "position": "seat",      "gain": 100,
      "effects": { "abs": { "on": false, "gain": 100 } } },
    { "name": "Seat back", "output": 0, "channel": 1, "position": "seat_back", "gain": 70, "high_cut": 60,
      "effects": { "road": { "on": true, "gain": 50 } } },
    { "name": "Pedals",    "output": 1, "channel": 0, "position": "pedals",    "gain": 100, "low_cut": 25,
      "effects": { "engine": { "on": false, "gain": 100 }, "kerbs": { "on": false, "gain": 100 } } }
  ],
  "effects": [ { "id": "engine", "on": true, "gain": 20, "freq": 34 }, "…" ]
}
```

## Older settings

Settings saved before outputs and shakers (one device, a position per channel, a "same signal on every channel" switch, and a front/rear mix per effect) are converted on load: the device becomes one output, each used channel a shaker at its position (every corner when the mono switch was on), and each effect's front/rear mix becomes per-shaker "plays weaker / off" settings, so every shaker plays what it did. Effect strengths and tones are kept. Per-car profiles keep their own effect tuning; their front/rear mixes give way to the shared shaker settings.
