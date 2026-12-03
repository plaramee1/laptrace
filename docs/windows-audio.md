# Windows: shakers, push-to-talk, the engineer's voice, pit-wall auto-open (#263)

Part of the Windows port (#252), on top of the platform layer
([windows-platform.md](windows-platform.md)). Linux is unchanged: PipeWire
tools, systemd units.

## Audio devices: `crate::platform::audio`

| | Linux (`audio_unix.rs`) | Windows (`audio_windows.rs`) |
|---|---|---|
| List outputs (Shakers page) | `pactl -f json list sinks` | WASAPI render endpoints (cpal) |
| A device's name | PipeWire sink / source name | WASAPI endpoint id (`wasapi:{0.0.0.00000000}.{guid}`), stable across restarts and replugging |
| Label | PipeWire description | the endpoint's friendly name ("Speakers (USB Audio Device)") |
| Shaker output | `pw-cat` to one sink, never the default; a one-page pipe paces the synth | a WASAPI stream on that endpoint with the device's channel count (ours first, the rest silent) at 48 kHz; a ~21 ms queue the synth blocks on paces it |
| Push-to-talk mic | `parec` 16 kHz s16 mono | the mic's own format, mixed to mono and converted to 16 kHz s16 when you let go |
| Health "no answer" | PipeWire (pactl) | Windows audio (WASAPI) |

`audio_common.rs` is the API both share (`Sink`, `Source`, `Playback`,
`Capture`, `list_sinks`, `sources`) plus the pure parts (the sample queue,
channel spreading, resampling, 16-bit conversion), tested on both targets.
`shaker/output.rs` and `ptt.rs` call it and no longer name PipeWire.

The mic picker prefers a Logitech PRO X headset by name on Linux and by label
on Windows ("Microphone (PRO X Wireless Gaming Headset)"). Monitors of outputs
are never offered as microphones.

The wheel's talk button on Windows: ptt.rs polls every joystick's buttons
every 20 ms through #255's winmm reader (`platform::poll_joystick_buttons`)
and turns them into the same press/release events as evdev on Linux
(`input_win32::ButtonPoller`, same button codes, so "Set talk button" and the
labels work the same). A joystick is named by its product name; two with the
same name get "#2". A button held when the wheel appears is not a press. Under Wine, the first winmm joystick poll and the first WASAPI
enumeration hang if they run at the same moment, so both go through
`audio_windows::warm_up()` first (a one-time enumeration).

A device that disappears mid-drive (amp off, USB unplugged) makes the next
write fail; the shaker loop reports it and reopens 10 s later, as on Linux.

## The engineer's voice (Kokoro + Whisper)

The packaged zip (#256) installs the venv from the setup page or with
`setup-venv.ps1 -Kind voice`, and `start-laptrace.ps1` runs `voice\server.py`
beside the server. `packaging/windows/setup-voice.ps1` (run by `setup-venv.ps1`
at its end, or by hand) then:

1. says whether torch sees CUDA (an NVIDIA GPU) or runs on the CPU;
2. downloads Kokoro-82M and Whisper small.en (~0.9 GB) so the first start is quick;
3. starts the voice on a scratch port (8429), asks it to say "Box this lap.",
   feeds that back to Whisper, prints what it heard, and stops it.

`server.py` on Windows puts `torch\lib` and the `nvidia\*\bin` folders on the
DLL path so faster-whisper's ctranslate2 finds cuBLAS/cuDNN on the GPU. With no
NVIDIA GPU it falls back to the CPU by itself (`--cpu` forces it).

Health's "fix" line for the voice on Windows: restart laptrace; the log is
`%LOCALAPPDATA%\laptrace\voice.log`.

## Pit-wall auto-open

`deploy/windows/pitwall-launcher.ps1` (shipped at the top of the Windows zip) is the Linux watcher's twin (same
decision table, `-Test` runs it): it opens `/#/pitwall` in an Edge or Chrome
app window with its own profile (`%LOCALAPPDATA%\laptrace\pitwall-browser`)
when the game connects, and closes it a minute after the game goes, unless the
setting says leave it.

```powershell
powershell -ExecutionPolicy Bypass -File deploy\windows\pitwall-launcher.ps1 -Install [-Position 1920,0]
powershell -ExecutionPolicy Bypass -File deploy\windows\pitwall-launcher.ps1 -Uninstall
```

`-Install` registers the logon task `laptrace-pitwall` (no admin) and starts it.
`-Position` is the top-left of the monitor the pit wall should fill. Health
reads the task's state (`Get-ScheduledTask`, the same in every Windows
language): Off "Not installed" until then, OK while it runs.

## Testing

```sh
cargo test --no-run -p laptrace-server --target x86_64-pc-windows-gnu
WINEPREFIX=$PWD/wineprefix wine <exe> platform:: ptt:: health:: shaker::
WINEPREFIX=$PWD/wineprefix wine <exe> audio_windows --ignored   # records 0.5 s from the default mic
```

Under Wine on a Linux PC with PipeWire, the WASAPI tests see the real PipeWire devices through
winepulse: the outputs and mics are listed and found again by id, 0.3 s of
silence written to the first output takes ~0.27 s (paced by the device), and
the mic test gets 0.48 s of 16 kHz mono.
