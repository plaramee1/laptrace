# Live: dashboard, pit wall, phone view and stream overlay

These are the pages you use while you drive. They show what the car is doing right now: speed, gear, delta to your best lap, rivals, fuel and tyres. You can put them on a second monitor, a tablet, a phone on the wheel stand, or into your stream.

All of them need the game running and sending data to laptrace. They read the same live feed, so you can open as many as you like on as many screens as you like.

## On this page

- [The three driving pages](#the-three-driving-pages)
- [Dashboard](#dashboard)
- [Pit wall](#pit-wall)
- [Phone view](#phone-view)
- [Idle screen](#idle-screen)
- [Keep screen on](#keep-screen-on)
- [Recording chip (REC)](#recording-chip-rec)
- [Live coach panels: braking marker, corner feedback, grip meter](#live-coach-panels-braking-marker-corner-feedback-grip-meter)
- [Goals and plan lines](#goals-and-plan-lines)
- [Stream overlay](#stream-overlay)
- [Pit wall auto-open](#pit-wall-auto-open)
- [Try the pages without a game](#try-the-pages-without-a-game)

## The three driving pages

The dashboard, the pit wall and the phone view are "driving pages". They share a few habits:

- **They hide the top bar.** A faint **‹ laptrace** link appears top-left when you move the mouse. Click it, or press **Esc**, to go back to the page you came from.
- **Full screen.** Double-click the dashboard or the pit wall to toggle your browser's full screen. Double-click again to leave it.
- **They reconnect on their own.** If the server restarts, the page retries every second. You do not need to reload it.
- **Status text.** With no data you will see "waiting for the game…" (nothing has connected yet), "no telemetry — is the game running?" (the game is known but silent) or "server unreachable — retrying". If you see these and the game is running, see [troubleshooting](troubleshooting.md).
- **The reference lap is your personal best** for the current car and track. Delta, predicted lap and the braking marker all compare against it. With no best lap yet, the delta says "no best yet".
- **The live maps follow the car and track you are on.** Change game, track or car and the old outline is dropped. With no best lap there yet, the map draws your path as you drive.

Games: Assetto Corsa (AC), AC EVO and AC Rally use the same pages. Assetto Corsa Competizione (ACC) should work too, but it has not yet been checked in a live session. Some panels need the in-game laptrace app for AC (the CSP app). It adds every car's position and split times, and the assist and setup values. EVO publishes no sector times and no lap times for other cars, so those panels stay empty there. AC Rally has one car and no sectors.

## Dashboard

**What it is.** A full-screen dash for a monitor or tablet: gear, a shift-light bar, speed, pedals, live delta to your best lap, timing, fuel and tyres. A live track map and a timing table sit on the right.

![The full-screen dashboard with rev lights, speed, gear, delta, tyres and standings](../images/guide/dash.webp)
*The dashboard in a race: shift lights across the top, delta in the middle, standings on the right.*

**Open it.** **Dashboards → Dashboard**, the address `#/dash`, or press `g` then `d`.

**Read it.** There is nothing to click.

- A 24-segment RPM bar runs across the top. It goes green, yellow, then red. The whole bar flashes at 95% of max RPM, which is your shift light.
- Big **km/h**, a big gear and the RPM in numbers.
- Three pedal bars: clutch, brake and gas. The clutch bar shows how far the pedal is pressed.
- **vs best** is the live delta to your best lap. Green means faster, red means slower. Next to it is the **predicted** lap time.
- Car row: **Brake bias**, **TC**, **ABS**, **Engine brake** and **Tyres psi · °C**. The four tyre cells read cold under 65 °C and hot over 105 °C. The first four need the CSP app and show "–" without it.
- Bottom row: **Lap** (current time), **Last**, **Best**, **Sector** (with the previous sector time), **Laps** and **Fuel** (litres).
- The live track map is drawn from your best lap, or from the path as you drive it. You are a blue dot. Other cars are numbered dots, and cars in the pit lane are grey. A rally stage is not a loop, so its start is marked with a green **S** and its finish with a chequered mark.
- [Race tools](#race-tools-gap-trend-ideal-lap-fuel-to-add): the gap trend, your ideal lap and the fuel to add.
- The timing table has **P**, **Driver**, **Best**, **Last** and **Gap**, for up to 24 cars. In a race it follows the race order. Cars in the pits show "· PIT".

**Tips and limits.**

- Without the CSP app in AC, the side panel says "Other cars need the laptrace CSP app (apps/lua/laptrace)." ACC shows every car's position without it.
- The [braking marker, corner flash and grip meter](#live-coach-panels-braking-marker-corner-feedback-grip-meter) and the [plan line](#goals-and-plan-lines) are drawn over this page.
- Needs a live session.

## Pit wall

**What it is.** A dense race board for a second monitor or a tablet. It has the leaderboard, a track map, rivals, lap and sector times, assists, fuel, a pit-stop planner, telemetry traces, tyres, brakes, damage and the controls for the race engineer. It is the page that talks to you, so keep it open when you want the engineer's voice. See [Coaching and race engineer](coaching-and-engineer.md).

![The pit wall during a race with timing tower, track map, engineer panel, tyres, fuel and strategy](../images/guide/pitwall.webp)
*The pit wall during an eight-car race.*

**Open it.** **Dashboards → Pit wall**, the address `#/pitwall`, or press `g` then `p`. [Pit wall auto-open](#pit-wall-auto-open) can open it for you when the game starts.

**Read it.** Panels, roughly top to bottom:

- **Header cards:** the session type (Practice, Qualify, Race, Hotlap, Time attack, Drift or Drag), the lap count such as "L5/10", **Position**, **Time left**, **Last lap**, **Best lap** and **Overall best**. Purple is the best of all cars. Green is your own best.
- **Leaderboard:** columns **P**, an arrow for places gained or lost since the start (races only), **Driver**, **Pit** (stops), **Lap**, **Gap** (to the leader), **Int** (to the car ahead), **Best**, **Last**, **S1**, **S2** and **S3**. A purple sector is the overall best. Green is your own best. Yellow is anyone else's.
- **Track:** the circuit outline from your best lap (or the path you drove) with every car numbered by position. You are yellow. A rally stage shows a green **S** at the start and a chequered mark at the finish.
- **Track relative:** the nearest car behind and the nearest ahead on the road, with the time gap at your pace. Between them is "▲ you". Under it is the **Rival** row, which compares your last lap with the car ahead. See [Coaching and race engineer](coaching-and-engineer.md#race-pace-vs-the-car-ahead-rival-row).
- **Spotter indicator:** a small car with a bar on each side. A bar lights up when a car is alongside. See [Spotter](coaching-and-engineer.md#spotter).
- **Engineer bar:** the on/off switch, voice, mode and chattiness for the engineer, plus push-to-talk. See [Engineer bar](coaching-and-engineer.md#engineer-bar).
- **Lap times:** **estimated lap** (with the delta), **last lap** and **best lap**.
- **Sectors:** **current lap** and S1 to S3 live, with the delta to your best split.
- **Car:** tiles for **TC**, **ABS**, **BB** (brake bias), **EB** (engine brake) and **MAP** (fuel map). Without CSP it says "needs the laptrace CSP app".
- **Fuel:** **litres**, **avg / lap**, **laps**, **time left** and **at finish**. At finish is your margin; it turns red when you are short. In a lap race it counts laps. In a timed race it counts the clock.
- **Strategy:** the stint and pit planner. See [Strategy panel](coaching-and-engineer.md#strategy-panel).
- **Telemetry:** pedal bars, plus a scrolling trace of speed (green), RPM (red) and gear (yellow).
- **Tyres:** for each wheel (FL, FR, RL, RR), the hot pressure, a line from the [tyre pressure coach](coaching-and-engineer.md#tyre-pressure-coach) such as "set -0.4" or "ok", inner, middle and outer temperatures, core temperature and wear.
- **Brakes:** a big disc temperature per wheel on a blue-green-red gauge. The states are cold (under 150 °C), warming, ok (300 to 600 °C), hot and fade (800 °C and over).
- **Damage:** front, left, rear and right, each "OK" or a value. In AC Rally it says **Not published by AC Rally**: the game does not send damage.
- **Tyre pressure history:** pressure lines per wheel over about five minutes.

The [race tools](#race-tools-gap-trend-ideal-lap-fuel-to-add) add a gap trend, your ideal lap and the fuel to add.

The top of the board also holds the [recording chip](#recording-chip-rec), your [goals and session plan](#goals-and-plan-lines), the corner trainer and the spoken debrief bar. These are explained in [Coaching and race engineer](coaching-and-engineer.md).

**Tips and limits.**

- Best in AC with the CSP app. It adds every car, the sector times, the assist values and fuel per lap. The relative panel and the Rival row need every car's data.
- Tyre wear, brake temperature and damage depend on what the game publishes. A game that publishes nothing shows zeros.
- If an ACC or AC Rally process has been running for a while and nothing arrives, the pit wall says **game running, no telemetry: bridge not started**, with a **How to fix** link (Linux only; see [Launchers and mods](launchers-and-mods.md#the-bridge-in-acc-and-ac-rally)).
- Needs a live session.

### Race tools: gap trend, ideal lap, fuel to add

These are on the pit wall and the dashboard.

- **Gap trend.** For the car ahead and the car behind: **▲** you are gaining on it, **▼** you are losing to it, with the rate in seconds per lap. **holding** means under 0.05 s per lap. **measuring** means there is not enough history yet (at least 10 seconds). It starts again when the neighbour changes.
- **Ideal lap.** **ideal · session** is your best sectors of this session added together. **ideal · all time** is the same over your recorded laps.
- **Fuel.** **laps of fuel** left, and the litres **to add** at the next stop, with when to box. When the fuel reaches the flag it says **no stop** and how many litres you have spare. It uses the same numbers as the [strategy panel](coaching-and-engineer.md#strategy-panel).

The gaps are worked out from track position at your pace, so read the trend as a guide.

## Phone view

**What it is.** A landscape dashboard for a phone mounted over the wheel. It was designed on an iPhone XR (896 by 414). It shows a big gear, a 16-segment shift-light bar, speed, pedals, delta to your best, and your lap times and position.

![The phone view in landscape: speed, gear, delta, lap and position](../images/guide/phone.webp)
*The phone view, landscape.*

**Open it.** **Dashboards → Phone**, or type `http://<PC address>:8420/#/phone` into the phone's browser. Use your PC's address on your home network. The phone and the PC must be on the same network.

**Use it.**

- On an iPhone, tap Share → **Add to Home Screen**, then open laptrace from the new icon. That gives you true full screen. Until you do, the page reminds you: "For full screen: Share ▸ Add to Home Screen, then open laptrace from the icon."
- You see **km/h**, the pedals, **vs best** with "→ predicted", **Lap**, **Last**, **Best** and **Pos** (for example 3/8 in a race).
- The [goals line](#goals-and-plan-lines), the plan line, the [braking marker and corner flash](#live-coach-panels-braking-marker-corner-feedback-grip-meter) show here too.
- When the game is not sending data, a **Launch EVO** button appears. It opens the [phone launcher](launchers-and-mods.md), where you can pick Continue or a favourite. That button is for EVO only.
- With no game sending data, the [idle screen](#idle-screen) covers the page.
- The page reconnects at once when iOS wakes the screen.

**Tips and limits.** It works with all games. The phone's microphone is not used, and push-to-talk is not on this page. The [keep screen on](#keep-screen-on) chip is on by default here.

## Idle screen

**What it is.** A waiting screen instead of empty gauges: your race number in a coloured roundel, your name and country flag, your team, the time, "Waiting for the game…" and your last session ("Last: car at track · 2 h ago").

**Where.** The phone view, the dashboard and the pit wall. It shows when the page opens with no game, goes away when data arrives, and comes back after a minute without it. The pit wall starts on the live board and switches to idle after that minute.

**Set it up.** **System → Settings → Driver**: on or off, **Name**, **Number**, **Team**, **Country** (two letters) and **Colour**. With no name it uses the one the game reports. With no number the roundel shows your initials. The pit wall has its own switch, **Settings → Pit wall → Idle screen on the pit wall**, on by default and saved in that browser.

**Tips and limits.** To avoid burn-in the card moves a little every minute and the screen dims over ten minutes. The pit wall does not go idle while it is showing the "no telemetry" warning.

## Keep screen on

**What it is.** A chip that stops a phone or tablet screen from sleeping while a driving page is open. Plain `http://` pages have no wake-lock feature in the browser. laptrace plays a silent looping video instead, which keeps the screen awake.

**Open it.** It sits on the phone view and at the bottom of the pit wall map.

**Use it.** Tap the chip. It shows one of four states:

- **Screen stays on:** working.
- **Tap to keep screen on:** the browser needs one tap first.
- **Can't keep screen on:** the browser refused. Tap to try again.
- **Screen can turn off:** switched off. Tap to turn it on.

**Tips and limits.** The choice is remembered per browser. It defaults to on for the phone view and off for the pit wall.

## Recording chip (REC)

**What it is.** A chip at the top of the pit wall that shows whether laps and sessions are being saved. You can pause saving by hand. Live data, the engineer and shakers keep working while paused.

**Open it.** On the pit wall, `#/pitwall`. The search palette (Ctrl-K, or Cmd-K) also has **Pause recording** and **Resume recording**.

**Use it.** Click the chip to pause or resume. It reads:

- **● REC:** laps are being saved.
- **⏸ Recording paused:** you paused it. Laps are not saved until you click again.
- **⏸ Not recording: EVO session type N (free roam?):** automatic. EVO session types other than practice, qualifying, race and hotlap are not recorded. Click it to pause by hand as well.

**Tips and limits.** The automatic skip is EVO only. AC sessions are never filtered. Your choice survives a server restart. The [Health page](settings-and-system.md) has a "Recording" check.

## Live coach panels: braking marker, corner feedback, grip meter

**What they are.** Three on-screen aids that compare you with your best lap while you drive.

- **Braking marker.** A countdown to the next braking point of your best lap, for example "BRAKE 120 m". Where your best lap lifts instead of braking, it reads "LIFT 80 m". It starts at 200 m. Within 25 m after the point it flashes the bare word.
- **Corner feedback.** Right after each corner, a flash such as "T4 −0.12" shows for 3 seconds. Green is time gained, red is time lost. If you lost more than 0.1 s, a hint follows for 4 seconds: "Brake N m later", "Carry more speed: X vs Y km/h", "Brake harder, later" or "Back on the power earlier".
- **Grip meter.** A percentage chip next to the corner flash, titled "Grip used vs the simulated lap". It is how much of the simulated lap's cornering speed you used. It turns red at 70% and below and green at 100%.

**Open it.** They appear on the dashboard, phone view and pit wall. There is nothing to click.

**Tips and limits.**

- They need a best lap for the car and track. The first lap on a new combination shows nothing.
- The grip meter also needs the simulated lap for that car and track. See [the RL driver page](rl-driver.md) for where the simulated lap comes from.
- Works in all games that give you a best lap.

## Goals and plan lines

The pit wall shows your session goals (chips and a **+ Goal** button) and your session plan (a **Plan** row with a **Pick** button). The phone view shows a compact goals line and a plan line. The dashboard shows the plan chips under the map. They are explained in [Session goals](coaching-and-engineer.md#session-goals) and [Session plan](coaching-and-engineer.md#session-plan).

## Stream overlay

**What it is.** A transparent heads-up display (HUD) you add to OBS as a browser source. The builder page has a live 1920 by 1080 preview and writes the URL for you. (Recording your screen into laps is a different feature: see [Video and OBS](video-and-obs.md).)

**Open it.** **Dashboards → Overlay**, or `#/overlay`. The overlay itself lives at `/overlay.html`. The builder works without a game. The preview then reads "waiting for the game…", and the HUD only shows data in a live session.

**Use it.**

1. Pick a **Preset**: **Full**, **Minimal** (speed, gear, RPM, delta), **Timing** (delta, times, sectors, map) or **Inputs** (speed, gear, RPM, inputs).
2. Under **Show**, tick what you want: **Speed**, **Gear**, **RPM**, **Inputs**, **Delta**, **Times**, **Sectors**, **Map**.
3. Set **Position** (bottom left, bottom centre, bottom right, top left or top right).
4. Set **Size** (0.5x to 3x) and **Background** (0 to 100%; 0 means no panel behind the numbers).
5. Choose **Speed in** km/h or mph.
6. Choose **Updates**: 60 / s, 30 / s or 15 / s (lightest).
7. Press **Copy**, or **Open** to try it in a new tab.
8. In OBS, add a **Browser** source (Sources → Browser). Paste the URL and set width 1920 and height 1080.

The HUD can show gear, speed, a 20-segment RPM bar, delta with predicted lap ("no PB" without a best lap), a throttle and brake trace, Lap, Last, Best and Pos (or Laps), sector boxes, and a small track map with the cars.

**Tips and limits.**

- Everything is stored in the URL. There are no server settings. The URL also accepts `trace` (seconds of input history, 2 to 20, default 6). It has no control in the builder.
- The sectors widget is hidden in EVO, which has no sector data. The map needs a best lap, or draws the path you drive.

## Pit wall auto-open

**What it is.** A small background helper. When the game connects, it opens the pit wall in its own browser window on the monitor you chose. It closes that window a minute after the game goes, unless you set it to leave it. If you close the window yourself, it stays closed until the game next connects after a break of over a minute.

**Open it.** It is not a page. The Linux deploy installs it as a user service (`laptrace-pitwall.service`) with a KDE Plasma window rule. On Windows, install it with:

```
powershell -ExecutionPolicy Bypass -File deploy\windows\pitwall-launcher.ps1 -Install
```

Add `-Position 1920,0` to choose where the window goes, or `-Uninstall` to remove it. Details are in [Windows audio, shakers and pit wall](../windows-audio.md) and, for Linux, [the Linux guide](../linux.md).

**Tips and limits.**

- On Linux, set the monitor with `PITWALL_OUTPUT` in `deploy/deploy.env`. The watcher itself reads `LAPTRACE_URL` (default `http://localhost:8420`), `PITWALL_PROFILE_DIR`, `PITWALL_POLL_S` (3) and `PITWALL_GRACE_S` (60).
- Linux needs KDE Plasma. Windows needs Edge or Chrome.
- There is no on/off switch on the web pages. The [Health page](settings-and-system.md) shows its state: OK, or Off when it is not installed.

## Try the pages without a game

If you build laptrace from source, a fake game feed lets you see the live pages with no game running. Start the server, then in another terminal run one of these:

```
cargo run -p laptrace-server --example fake_ac
cargo run -p laptrace-server --example fake_acc
cargo run -p laptrace-server --example fake_rally
```

`fake_ac` is a synthetic AC with eight named cars. It runs a race by default. `fake_acc` also does EVO if you set `FAKE_GAME=evo`. Useful switches: `FAKE_LAP_S` (lap length in seconds, default 90), `FAKE_SESSION` (1 practice, 2 qualifying, 3 race, 4 hotlap), `FAKE_PRACTICE=1`, `FAKE_LOCKUPS=1`, `FAKE_BALANCE=1`, `FAKE_PIT_S=n`, `FAKE_SPOTTER=1` and `FAKE_PORT` (UDP port, default 8421). The fake feed has no AI line, no setup and no fuel data. `replay_ac` replays laps you recorded (from a copy of your database) as a live race with a made-up AI field; it is what the README's pit wall picture comes from (see `site/README.md`). Never point a test server at your real database.

**See also:** [Coaching and race engineer](coaching-and-engineer.md) · [Laps and analysis](laps-and-analysis.md) · [Video and OBS](video-and-obs.md) · [Launchers and mods](launchers-and-mods.md) · [Settings and system](settings-and-system.md) · [Troubleshooting](troubleshooting.md) · [Guide index](README.md)
