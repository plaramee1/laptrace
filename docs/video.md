# Video synced to telemetry

OBS records the screen. laptrace learns when each recording started and
plays the right part of the file next to each lap on the compare page:
hover the charts or the track map and both videos show that point of each
lap; press Play (or space) and both videos run on the replay's clock.
Nothing is cut or re-encoded: a lap is "this file from second N".

Recordings are on the **Video** page (`#/video`, in the menu); the settings
and the OBS setup are in **Settings → Video** (`#/settings/video`).

## Requirements

- **OBS Studio 28 or newer** on the PC running the game. The WebSocket
  server laptrace talks to is built into OBS since 28; nothing to install.
- OBS's recording folder must be readable by the laptrace server. The
  simple case is OBS and laptrace on the same PC.
- `ffprobe` and `ffmpeg` (FFmpeg) on the server's `PATH` are optional:
  laptrace uses them to read each file's length (else the file's times) and
  to spot recordings whose picture froze.

## One-time OBS setup

### The button: Settings → Video → Set up OBS for me

Start OBS once (skip or finish its wizard), **close it**, then press
**Set up OBS for me**. It edits OBS's own files:

- turns on the WebSocket server (port kept, 4455 by default) with a
  password, and stores the address and password in laptrace: OBS's own
  password if it has one, else a new random one;
- sets the recording folder to laptrace's *Recording folder*;
- sets the recording format to Hybrid MP4 (OBS 30.2+; Fragmented MP4 on
  30.0–30.1, MKV before): seeks well and survives a crash;
- turns automatic file splitting off;
- makes a "laptrace" profile (1920x1080 canvas and output) and a scene with
  a screen capture when OBS has none yet. The capture is scaled to fit the
  canvas, so a 4K screen is recorded whole instead of its top-left quarter;
- mutes the scene's microphone while **Record microphone** is off.

It looks in `~/.config/obs-studio` (or `$XDG_CONFIG_HOME/obs-studio`), the
Flatpak's `~/.var/app/com.obsproject.Studio/config/obs-studio`, and
`%APPDATA%\obs-studio` on Windows, and sets up every one it finds. Each file
it changes is copied first to `<OBS folder>/laptrace-backup/<date_time>/`
(same path under it); copy them back to undo. Pressing it again changes
nothing. A checklist shows what is set, and **Test connection** tries the
WebSocket once.

OBS writes its files when it closes, so the button refuses while OBS runs.
If laptrace is already connected to it, **Apply through OBS** sets folder,
format and splitting over the WebSocket instead, mutes the microphone inputs
(while **Record microphone** is off) and fits screen captures that have no
bounds to the canvas.

Still yours to do in OBS: pick the screen or window in the capture source
(the PipeWire portal asks once), and the encoder if you want hardware
encoding. The manual steps below do everything by hand.

### Linux

1. Install OBS from your distribution or Flathub. Start it once and skip or
   finish the auto-configuration wizard.
2. **Sources → +**: *Screen Capture (PipeWire)* for the monitor the game is
   on, or *Window Capture (PipeWire)* for the game window. Choose it in the
   portal dialog (tick "remember" if offered, so it does not ask each time).
   On X11 use *Screen Capture (XSHM)*.
3. **Settings → Output → Recording**:
   - Recording Path: `~/Videos` (or set *Recording folder* on the Video page
     to match). With the Flatpak build, make sure the folder is one the
     sandbox can write to.
   - Recording Format: **Hybrid MP4** (or MP4).
   - Encoder: hardware H.264 (NVENC on NVIDIA, VA-API on AMD/Intel) if
     listed, else x264.

### Windows

1. Install OBS from obsproject.com. Start it once; the auto-configuration
   wizard's "optimize for recording" is fine.
2. **Sources → +**: *Game Capture* (mode "Capture specific window", pick the
   game) or *Display Capture* for the whole monitor. Display Capture is the
   safer choice for games that switch between windowed and full screen.
3. **Settings → Output → Recording**:
   - Recording Path: `C:\Users\<you>\Videos` (OBS's default) or set
     *Recording folder* on the Video page to match.
   - Recording Format: **Hybrid MP4** (or MP4).
   - Encoder: NVIDIA NVENC H.264, AMD HW H.264 or QuickSync H.264 if
     listed, else x264.

### Both

4. **Settings → Advanced → Recording**: leave *Filename Formatting* at the
   default (`%CCYY-%MM-%DD %hh-%mm-%ss`); laptrace reads the start time
   from it for files it did not see OBS start. Leave **automatic file
   splitting off**: laptrace times one start per file.
5. Quality: "High Quality, Medium File Size" at 1080p60 is roughly
   10–15 GB an hour. MKV also plays in the browser, but MP4 seeks faster.
6. **Tools → WebSocket Server Settings**: tick *Enable WebSocket server*,
   keep port 4455 and authentication on, click *Show Connect Info* and copy
   the server password.
7. On the **Video** page: paste the password, keep the address
   `ws://localhost:4455` (use the PC's address instead if OBS runs on
   another machine), Save. Within 10 s the status line says "OBS connected".
8. Optional: tick **Auto record** to have laptrace start OBS's recording
   whenever a game is sending telemetry and stop it 30 s after the game goes
   quiet. It only ever stops a recording it started.
9. **Record microphone** is off by default: laptrace mutes OBS's microphone
   inputs before it starts a recording (game and desktop audio stay on).
   Tick it to record your voice too. Changing it applies at once while OBS is
   connected. *Set up OBS for me* and *Apply through OBS* mute the
   microphone as well while it is off.
10. **Recording frame rate** (30 or 60, default 60): laptrace sets it in OBS
    over the WebSocket when you change it and before each recording. OBS
    refuses while something is recording; the Video page then says the frame
    rate applies after the current recording, and laptrace sets it when that
    recording stops. *Set up OBS for me* writes it into the profile.

OBS must be running (minimised is fine) to record. Do not pause a
recording: a pause shifts everything after it.

## How the sync works

- When OBS reports "recording started", laptrace asks OBS for the
  recording's duration five times and takes
  start = (asked + answered) / 2 − duration from the quickest round trip.
  OBS counts that duration in encoded frames, so it is the file's own clock;
  on the same PC this lands within a few ms (a unit test against a fake OBS
  checks ≤ 5 ms). The file is registered when OBS reports it stopped, so a
  recording shows up on the compare page once it is stopped.
- A lap starts at `recorded_at − lap_ms` (when laptrace saved it, minus its
  time), so lap time *t* is at second `lap start + t − recording start` of
  the file.
- Any other video file in the recording folder (laptrace was not running, or
  a clip from something else) is added within a minute with its creation
  time as the start ("timed from the file" on the Video page): good to a
  fraction of a second.
- In the browser, a paused frame is the exact frame for the cursor, and
  during replay each video is kept on the replay clock by trimming its
  playback speed by up to 5% (and seeking if it is ever more than 150 ms
  off). On a 60 fps test video with burned-in timestamps: paused within
  1 ms, playing within 11 ms.
- What is left is the capture delay between the game drawing a frame and
  OBS capturing it, usually one or two frames. If the picture runs early or
  late, use **Sync −50 / +50** under either video on the compare page; it is
  saved per recording.

## Watching a recording

**▶ Play** on a recording on the Video page opens it in a player above the
list: file name, start time and length, the browser's own controls, and
under it a chip for every lap saved while it was recording ("Lap 4 ·
1:32.456", marked *invalid* or *outlap* when it was not a clean timed lap).
A chip jumps to where that lap's timer reads 0 (with the recording's sync
nudge applied), and the chip of the lap on screen is highlighted. One
recording plays at a time.

With the player focused (it is when it opens; click it otherwise): **space**
play/pause, **← / →** 5 s back/forward, **f** full screen.

The browser only asks for the parts of the file it plays (range requests),
so a long recording starts and seeks at once. **Close**, opening another
recording, or leaving the page drops the file, so it stops loading.

## Keep the screen on while recording

When the screen goes to sleep, the desktop stops drawing and OBS's screen
capture keeps handing out the last picture: the file has live game audio over
one frozen frame. On one PC, 84 of 85 unattended recordings came out like that.
OBS's own "inhibit sleep" while recording does not help when the screen was
already off when the recording started (auto record started by a game launched
with nobody at the desk).

Worse, the capture does not recover when the screen comes back on. Seen on
KDE Plasma 6: OBS's PipeWire screen capture stayed on the picture from when the
screen first went off, for hours, through the screen coming back on and new
recordings starting. So keeping the screen on only *during* a recording is not
enough when laptrace starts recordings by itself.

**Settings → Video → Keep the screen on while recording** (on by default):
while OBS is recording (any recording laptrace sees, not only ones it started),
while OBS is connected and **Auto record** is on (a game may start a recording
at any time), and while the RL night training loop runs, laptrace asks the
desktop not to blank the screen, and turns it back on if it is off. With Auto
record off, the screen may sleep between recordings.

If the capture is already stuck (the Video page flags recordings as frozen
even though the screen is on), OBS has to pick the screen again: open the
*Screen Capture (PipeWire)* source's properties and choose the screen (or
restart OBS). laptrace does not do this itself: pressing the source's **Reload**
over the WebSocket left it empty in a test, until the screen was picked again. The Video page's status
line says "screen kept on" while it holds. It lets go when the recording stops,
OBS closes, the setting is turned off, or the server stops (the desktop drops
the request of a process that is gone). It logs once each time it takes and
releases the screen.

How, per desktop:

| | keep it on | turn it back on |
|---|---|---|
| KDE Plasma (KWin) | `org.freedesktop.ScreenSaver.Inhibit` over D-Bus (listed in the power manager's inhibitions) | `SimulateUserActivity` wakes a screen the power manager turned off; `kscreen-doctor --dpms on` one turned off by hand |
| GNOME | `org.freedesktop.ScreenSaver.Inhibit`, else `org.gnome.SessionManager.Inhibit` (idle) | `org.gnome.ScreenSaver.SetActive(false)` |
| wlroots (Sway, Hyprland, ...) | `systemd-inhibit --what=idle` if no ScreenSaver service (honoured by idle daemons that read logind, e.g. swayidle) | `wlopm --on '*'` or `swaymsg 'output * dpms on'` |
| X11 | as above | `xset dpms force on` |
| Windows | `SetThreadExecutionState(ES_CONTINUOUS \| ES_DISPLAY_REQUIRED)` | a zero mouse move |

Tested on KDE Plasma 6 (Wayland): the hold shows up in the power manager's
inhibitions and goes away on stop; `kscreen-doctor --dpms on` turns screens on
in under a second. The rest are best effort. Whether a screen is off is read
from `/sys/class/drm/*/dpms` (connected outputs). While it holds, laptrace looks
again every 30 s and turns the screen back on if something turned it off. If
nothing works, the log says what it tried.

### Frozen recordings

After OBS stops a recording, and for every recording not looked at yet (two a
minute), laptrace samples frames across the file with `ffmpeg` (one a minute,
4 to 30, shrunk to 64×36 grey) and compares neighbours. Identical samples
covering half the recording or 5 minutes of it get **picture froze (screen was
off?)** on the Video page; hover it for where it froze and the bitrate. On the
PC above, frozen samples were exactly equal and real ones 10–70 grey levels
apart. Without `ffmpeg` it goes by the bitrate instead: under 0.015 bits per
pixel per frame (a frozen 1080p60 file is 0.4–1.5 Mb/s, a real one about 10).
Recordings under 20 s are not judged.

## Storage

- **Storage limit** (default 200 GB) with **When full: delete the oldest
  recordings** on: after each new recording and every minute, laptrace
  deletes the oldest files it registered until the total fits. Tick
  **keep** on a recording (a PB, a race) and it is never deleted. Untick
  *When full* or set the limit to 0 to never delete anything.
- **Delete** on the Video page removes one file from disk right away.
- laptrace only ever deletes files listed on the Video page, never anything
  else in the folder.

## Test servers

Background work (OBS connection, folder scan, storage limit) only runs on a
server on the default port (8420). A test server on another port needs
`LAPTRACE_VIDEO=on`, and should set `LAPTRACE_VIDEO_DIR` to a scratch folder
so it never scans or cleans up your real recordings.

A test server must also set `LAPTRACE_OBS_DIR` to a scratch copy of an OBS
folder before *Set up OBS for me* works (`LAPTRACE_OBS_LAYOUT=flatpak|windows`
picks the layout); it never touches the real OBS config.

## API

| Route | |
|---|---|
| `GET /api/video` | settings (no password), OBS state, `awake` (screen kept on: `held`, `why`, `how`, `error`), recordings with lap counts and `check` (`frozen`, `frozen_from_s`, `bpp`, `mbps`, `by`), space used |
| `PUT /api/video/settings` | `dir`, `limit_gb`, `cleanup`, `obs_url`, `obs_password` (absent = unchanged), `auto_record`, `record_mic`, `fps`, `keep_awake` |
| `POST /api/video/scan` | look in the folder and apply the limit now |
| `POST /api/video/import` | `{ path, start_ms }`: register a file in the folder with a known start |
| `GET /api/video/lap/{id}` | `{ url, lap_start_s, duration_s, offset_ms, source }` or 404 |
| `GET /api/video/file/{id}` | the file, with range requests |
| `GET /api/video/recordings/{id}/laps` | the laps saved during the recording, in order: `{ id, lap_number, lap_ms, valid, kind, track, car, start_s }`, `start_s` = where the lap's timer reads 0 in the file |
| `PUT /api/video/recordings/{id}` | `{ offset_ms?, keep? }` |
| `DELETE /api/video/recordings/{id}` | delete the file |
| `GET /api/obs/setup` | OBS folders found, whether OBS runs, the checklist |
| `POST /api/obs/setup` | edit OBS's files (409 while OBS runs), back them up, store port and password |
| `POST /api/obs/setup/live` | set folder, format and splitting in the running OBS over the WebSocket |
| `POST /api/obs/test` | `{ url?, password? }`: connect once → `{ ok, obs_version, error }` |
