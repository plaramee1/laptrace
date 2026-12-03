# Video and OBS

laptrace can play your screen recording next to each lap. OBS records the screen as usual. laptrace works out when each recording started, so on the compare page it can show the right part of the video for lap A and lap B, in step with the charts and the track map. Nothing is cut or re-encoded: a lap is simply "this file, from second N". It works for every game.

You need OBS Studio 28 or newer (its WebSocket server is built in) on the PC running the game, and the recording folder must be readable by the laptrace server. The simple case is OBS and laptrace on the same PC. FFmpeg's `ffprobe` on the path is optional: laptrace uses it to read each file's length and falls back to the file's times without it.

On this page:

- [Set up OBS for me](#set-up-obs-for-me)
- [Video settings](#video-settings)
- [Auto record](#auto-record)
- [The Video page](#the-video-page)
- [Videos on the compare page](#videos-on-the-compare-page)
- [Storage limit and keeping recordings](#storage-limit-and-keeping-recordings)
- [Setting up OBS by hand](#setting-up-obs-by-hand)

## Set up OBS for me

![The Video card in Settings: OBS status and checklist, the Set up OBS for me button, recording folder, storage limit, WebSocket address, password and Auto record](../images/guide/settingsvideo.webp)

*Settings → Video on a PC where OBS has not been started yet: the checklist shows what the button will do.*

**What it is.** One button that edits OBS's own configuration files for you, so you do not have to dig through OBS's settings. It:

- turns the WebSocket server on, keeps OBS's password if it has one (otherwise makes a random one), and stores the address and password in laptrace;
- sets OBS's recording folder to laptrace's **Recording folder**;
- sets the recording format to Hybrid MP4 (OBS 30.2 and newer; Fragmented MP4 on 30.0 and 30.1; MKV on older versions), which seeks well and survives a crash;
- turns automatic file splitting off, because laptrace needs one start time per file;
- makes a profile and a scene called "laptrace" with a screen capture, if OBS has none yet.

**Open it.** Settings → Video (`#/settings/video`), in the **OBS** block at the top of the Video card.

**Use it.**

1. Start OBS once and skip or finish its first-run wizard, then close OBS completely. OBS rewrites its files when it closes, so the button is greyed out ("Close OBS first") while OBS runs.
2. Press **Set up OBS for me**. A checklist shows what is done (✓) and what the button will do (○): **Profile and scene**, **WebSocket server**, **Recording folder**, **Recording format**, **File splitting**.
3. Read the result line: "N OBS file(s) changed. Old ones backed up to <folder>. Start OBS." or "Nothing to change: OBS was already set up." Pressing it again changes nothing.
4. Start OBS. Within about ten seconds laptrace connects and the status chip reads "OBS connected".
5. Still in OBS: if the scene has no capture, add your screen or game capture, and choose a hardware encoder if you want one. On Linux the screen-capture portal asks which screen once.

**Other buttons.**

- **Test connection** tries the WebSocket address and password in the form once and answers "Connected to OBS <version>" or "Not connected: <reason>".
- **Apply through OBS** appears only while OBS is running and laptrace is connected. It sets the folder, format and file splitting through the WebSocket ("Set in OBS: …"). It cannot turn the WebSocket on, which is why the closed-OBS route above comes first.

**Tips and limits.** It looks in `~/.config/obs-studio` (or `$XDG_CONFIG_HOME/obs-studio`), in the Flatpak folder `~/.var/app/com.obsproject.Studio/config/obs-studio`, and in `%APPDATA%\obs-studio` on Windows, and sets up every one it finds. Before it changes a file it copies that file to `<OBS folder>/laptrace-backup/<date_time>/`; copy it back to undo. A test server needs `LAPTRACE_OBS_DIR` pointing at a scratch copy of an OBS folder (and `LAPTRACE_OBS_LAYOUT=flatpak` or `windows` to pick the layout) so it never touches your real OBS.

## Video settings

**What it is.** All the recording settings in one card.

**Open it.** Settings → Video, `#/settings/video` (it scrolls to the card). The same card has the OBS block described above. The recordings themselves are on the [Video page](#the-video-page).

**Use it.** The fields, as labelled:

- **Recording folder**: where laptrace looks for recordings. The default is your Videos folder.
- **Storage limit**: in GB. 200 by default, 0 means never delete.
- **When full**: tick "delete the oldest recordings (kept ones stay)". On by default.
- **OBS WebSocket**: `ws://localhost:4455` by default. Use the PC's address if OBS runs on another machine.
- **Password**: the OBS WebSocket password. The box shows "unchanged" when one is saved and "from OBS" when none is; leave it empty to keep the saved one.
- **Auto record**: see [Auto record](#auto-record).
- **Recording frame rate**: 30 or 60 (60 by default). laptrace sets it in OBS before each recording; if one is running it waits until it stops.
- **Record microphone**: off by default. While it is off, laptrace mutes OBS's microphone inputs before it starts a recording; game and desktop audio are not touched. Tick it to record your voice too. It applies as soon as you press **Save** if OBS is connected.

Press **Save**. You get "Saved. OBS reconnects within 10 s."

**Tips and limits.** Background work (talking to OBS, scanning the folder, applying the limit) runs on the normal server only. A test server on another port needs `LAPTRACE_VIDEO=on`, and should set `LAPTRACE_VIDEO_DIR` to a scratch folder so it never scans or cleans your real recordings.

## Auto record

**What it is.** laptrace starts OBS recording when a game starts sending telemetry, and stops it 30 seconds after the game goes quiet.

**Use it.** Tick **Auto record** ("start OBS recording while a game is running, stop 30 s after") in Settings → Video and press **Save**. It is off by default.

**Tips and limits.** OBS must already be running (minimised is fine) and connected. It only ever stops a recording that laptrace started, so a recording you began by hand is left alone. On the Video page the status then reads "OBS connected · ● recording (auto)".

## The Video page

**What it is.** The list of every recording laptrace knows about, whether OBS is connected or recording, and how much of the storage limit is used.

**Open it.** **System → Video**, or `#/video`.

**Use it.**

- The status line is one of "OBS connection off", "OBS not connected: <reason>", "OBS connected (<version>) · not recording" or "OBS connected · ● recording".
- The storage bar reads "<used> of <limit>" and adds "oldest deleted when full" when cleanup is on.
- The **Recordings** table has the columns **Recorded**, **Length**, **Size**, **Laps** (how many of your laps are inside), **Timed by**, **Sync** and **File**. **Timed by** says "timed by OBS" (laptrace saw OBS start it), "timed from the file" (it used the file's creation time) or "start given".
- Each row has a **keep** checkbox (never deleted automatically) and a **Delete** button (asks first, then removes the file from disk).
- **Look in the folder now** scans the folder and applies the storage limit, then says "N added, N deleted".
- The link **Settings → Video** goes to the settings.

**Tips and limits.** A recording is registered when OBS reports it stopped, so it shows up after you stop recording. A video file that laptrace did not see OBS start is picked up within a minute and timed from its creation time, which is good to a fraction of a second. Do not pause an OBS recording: a pause shifts everything after it. An empty list says "No recordings yet in <folder>."

## Videos on the compare page

**What it is.** Both laps' recordings side by side on the compare page, under the charts. Hover the charts or the track map and both videos jump to that point of each lap. Press Play (or Space) and both play on the replay's clock, with each video's speed nudged by up to 5 % to stay in step.

**Open it.** **Analyse → Laps**, pick two laps and open the comparison (see [Laps and analysis](laps-and-analysis.md)).

**Use it.** Each video has a header such as "A #4 · 1:32.405" and a bar with a sound button (only one lap's sound plays at a time), the source text, and **Sync −50** and **+50** buttons around the current offset ("in sync", "+50 ms"). Use them if the picture runs early or late: **−50** when the picture is late, **+50** when it is early. The offset is saved for that recording.

**Tips and limits.**

- Without a recording you see "No recording for this lap". If A is the ideal or simulated lap you see "Not a driven lap". If neither lap has video, "No screen recording for these laps. Video setup →".
- Accuracy: a paused frame is the exact frame for the cursor; during playback it stayed within about 11 ms on a test video. The remaining difference is the capture delay of one or two frames, which the Sync buttons correct.
- MP4 seeks faster than MKV.

## Storage limit and keeping recordings

With **When full** ticked and a limit above 0, laptrace deletes the oldest recordings it registered, after each new recording and every minute, until the total fits. Tick **keep** on a recording you want to protect, such as a personal best or a race. Untick **When full**, or set the limit to 0, to never delete anything. laptrace only ever deletes files listed on the Video page, never anything else in the folder. Plan for about 10 to 15 GB an hour at 1080p60 with "High Quality, Medium File Size".

## Setting up OBS by hand

If you would rather do it yourself, the full steps are in [Video synced to telemetry](../video.md). In short:

- **Linux:** add a source **Screen Capture (PipeWire)** or **Window Capture (PipeWire)** (on X11, **Screen Capture (XSHM)**).
- **Windows:** add **Game Capture** or **Display Capture**. Display Capture is safer if the game switches between windowed and full screen.
- **Settings → Output → Recording:** set the recording folder, the format to **Hybrid MP4** and a hardware encoder if one is listed.
- **Settings → Advanced → Recording:** leave **Filename Formatting** at its default, because laptrace reads the start time from it for files it did not see start, and leave automatic file splitting off.
- **Tools → WebSocket Server Settings:** enable the server, keep port 4455 and authentication on, and copy the server password.
- In laptrace, open Settings → Video, paste the password, keep the address and press **Save**.

The stream overlay for OBS (a browser source) is a different feature: see [Live pages](live.md).

See also: [Video synced to telemetry](../video.md), [Laps and analysis](laps-and-analysis.md), [Live pages](live.md), [Settings and system](settings-and-system.md), [Troubleshooting](troubleshooting.md), [Guide index](README.md).
