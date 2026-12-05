# Coaching and race engineer

laptrace has a voice in your ear. In a race it is a race engineer: it tells you gaps, fuel, position changes and when to box. In practice it is a driving coach: it finds the corner that costs you most and tells you what to try. A spotter calls cars alongside. After the session it can tell you how it went.

It all runs on your own PC. Rules in the server turn the live readings into short messages. A local text-to-speech service turns them into speech. The browser that has the pit wall open plays it, with an optional radio click and static. Nothing is sent to the internet.

## On this page

- [How the engineer works](#how-the-engineer-works)
- [Engineer bar](#engineer-bar)
- [Race engineer calls](#race-engineer-calls)
- [Practice and hotlap coach](#practice-and-hotlap-coach)
- [Push-to-talk](#push-to-talk)
- [Spotter](#spotter)
- [Race pace vs the car ahead (Rival row)](#race-pace-vs-the-car-ahead-rival-row)
- [Strategy panel](#strategy-panel)
- [Tyre pressure coach](#tyre-pressure-coach)
- [Session goals](#session-goals)
- [Session plan](#session-plan)
- [Session focus](#session-focus)
- [Corner coach (Train a corner)](#corner-coach-train-a-corner)
- [Chatty engineer](#chatty-engineer)
- [Spoken debrief](#spoken-debrief)
- [Session debrief (three things to work on)](#session-debrief-three-things-to-work-on)
- [Session summary on your phone](#session-summary-on-your-phone)
- [Co-driver and pace notes (AC Rally)](#co-driver-and-pace-notes-ac-rally)
- [RL driver tips](#rl-driver-tips)
- [After the session: corner coach on the compare page](#after-the-session-corner-coach-on-the-compare-page)

## How the engineer works

**What it is.** About ten times a second the server looks at the car and the session. When a rule fires, it queues a short message with a priority. The message is spoken in a local voice (Kokoro text to speech). Questions you ask by voice are turned into text by a local speech recogniser (Whisper). Both live in a small voice service on the PC running the game.

**Rules every call follows.**

- **No chatter.** Two messages are never closer than 8 seconds. Urgent calls wait only 3 seconds.
- **Quiet in corners.** Normal calls wait until you are on a straight: steering nearly straight, throttle over 70% and off the brake for a moment. They also go out when you are stopped or in the pits.
- **Priorities.** Messages are low, normal, high or urgent. A newer message of the same kind replaces one still waiting. A message that cannot be said in time (15 to 40 seconds) is dropped.
- **Chattiness decides who speaks.** Minimal, Normal and Chatty switch more rules on. Each call below says its level.
- **A new session resets it.** If the lap counter drops or the clock jumps back, the engineer starts fresh.

**What you need.**

- The voice service must be running. On Linux the deploy installs it as `laptrace-voice.service`. The first install downloads about 3 GB, and an NVIDIA GPU helps (the CPU works, slower). On Windows, add **Engineer voice** on the first-run setup page, or run `setup-venv.ps1 -Kind voice`. See [Linux](../linux.md) and [Windows audio](../windows-audio.md). The Health page tells you if it is not running.
- The pit wall page (`#/pitwall`) must stay open. The server hands the audio to that browser. If the voice service is down, the browser's own speech is used for the caption.
- The engineer is **off** until you switch it on. See the next section.

On Windows the voice and push-to-talk are implemented but have only been tested under Wine so far, not on a real Windows PC with the games.

## Engineer bar

**What it is.** The control strip for the engineer, with a test button and a caption of the last thing it said.

**Open it.** On the pit wall, the row under **Track relative**. See [Live](live.md#pit-wall).

**Use it.**

- **Engineer OFF** / **Engineer ON:** the main switch. The first click also unlocks sound in the browser.
- The **voice** select: six US and UK voices.
- The **mode** select: **Auto**, **Race** or **Coach**. Race is the race engineer. Coach is the driving coach. Auto picks the race engineer in a race and the coach in every other session.
- The **chattiness** select: **Minimal**, **Normal** or **Chatty**.
- **Spotter:** car left, car right, clear. See [Spotter](#spotter).
- **Brake points:** calls corners you braked much earlier than your best lap. See [Practice and hotlap coach](#practice-and-hotlap-coach).
- **Static:** a radio click and static before each message, with a volume slider.
- **Radio:** a band-pass and light saturation on the voice, so it sounds like a radio.
- A master **volume** slider.
- **Test:** says "Radio check. Engineer on the pit wall." It works with no game running.

Next to the strip you see "voice ready (<device>)" or "voice not running". A red "click to allow sound" means the browser needs one click after a page reload. The caption shows what was last said, how long ago, and how long the voice took ("312 ms"). Before anything is said it reads "Nothing said yet." If the voice failed it shows "no voice:" and the error.

**Tips and limits.**

- The radio settings (static, static volume, radio, volume) are remembered per browser.
- The engineer works in all games.
- A few settings have no control on the page. They can only be set through the server's settings API (`PUT /api/engineer/settings`): the minimum gap between calls (default 8 s), voice speed, the tyre temperature window (default 65 to 105 °C core) and a hot-pressure window.

## Race engineer calls

In race mode (or Mode **Race**) the engineer makes these calls. The level in brackets is the lowest chattiness that turns the call on.

- **Lap time at the line** (Normal; a personal best also at Minimal): "Personal best. One thirty-nine point four. Three tenths quicker." Otherwise the time and "x off your best." or "Right on your best."
- **Most time lost** (Normal): "Most time lost in turn 5. Three tenths." Worked out from the live delta across corners.
- **Gap ahead and car behind** (Normal): "Gap to <name>, one point four, closing" when the car ahead is under 5 seconds away. "<name> right behind, 0.7" when a car is within a second behind.
- **Purple sector** (Normal for the overall best, Chatty for your own best): "Purple sector two."
- **Position changes** (Minimal): "P three. Up one." or "Lost a place. P four." It waits until the position has held for 3 seconds.
- **Laps to go:** 5 and 2 laps to go at Normal. "Final lap." and "Chequered flag. P 3." at Minimal.
- **Clock milestones** in timed sessions: ten minutes and two minutes (Normal), five minutes and one minute (Minimal).
- **Fuel** (see [Strategy panel](#strategy-panel)): "Fuel for N laps." (low priority), "Fuel is short by N laps. Plan a stop." (high), "Box this lap. Add N litres." (urgent).
- **Race strategy at the start:** "One stop. Box end of lap fourteen, add twenty-two litres." Said once, and only when a stop is needed.
- **Damage** (urgent, any level): "Contact. Damage to the front." It names front, rear, left side or right side. Not in AC Rally, which publishes no damage.
- **Tyres** (Normal): "Front left is hot, 108 degrees," or cold. It fires after 15 seconds outside the temperature window.
- **Warm-up check** (Normal): at the race start, after the pits, or after a long yellow, once you pass 80 km/h: "Brakes are cold. Lean on them into the first corners." or "Tyres are cold. Build the heat before you push."
- **Rival and spotter calls:** see [Race pace vs the car ahead](#race-pace-vs-the-car-ahead-rival-row) and [Spotter](#spotter).
- **Lock-ups, brake bias, balance and track limits:** these also work in a race. See [Practice and hotlap coach](#practice-and-hotlap-coach).

Needs a live session.

## Practice and hotlap coach

In Mode **Coach**, or **Auto** outside a race, the engineer is a driving coach. Reference is your best lap, or your ideal lap (best sectors added together).

- **Lap time against your ideal:** "One forty point three. One point three seconds off your ideal." Only push laps count. Out laps and cool-down laps are ignored.
- **Focus corner:** after three push laps it picks the corner that costs most. "Focus, turn three. Three tenths a lap. You lose most of it on the way in. Try braking a touch later." It says if the loss is at entry (braking) or exit (throttle), and it can give a brake-release tip. It stays the focus until you find the time: "Turn three sorted. Two tenths better. Next, ...". After six laps without progress: "Let's leave turn three for now."
- **Consistency:** "Three laps within two tenths. Nice and consistent."
- **Run debrief** when you enter the pits: laps, best lap, your best three, what improved, what to keep working on, and the cold tyre-pressure change (see [Tyre pressure coach](#tyre-pressure-coach)).
- **Brake points** (the **Brake points** checkbox, Normal): "Turn five, you braked twelve metres early. Three tenths lost." It fires when you braked a corner 15 m or more earlier than your best lap and it cost 0.1 s or more. It does not speak in the pits or under yellow.
- **Lock-ups** (Normal): "Locking front left into turn three." After a call it stays quiet for three laps. **Wheelspin** (Chatty): "Wheelspin out of turn five. Easier on the throttle."
- **Brake bias** (Normal): after three laps with at least four lock-ups, mostly on one axle: "The fronts keep locking. Try the brake bias a click or two rearward." (or forward).
- **Balance** (Normal): "Pushing into turn three." "Loose in the middle of turn three." It needs the same corner to understeer or oversteer two laps running.
- **Track limits** (Normal): "Track limits at turn four again. That's two laps."
- **Session plan** on the out lap, and the **focus briefing** at pit exit. See [Session plan](#session-plan) and [Session focus](#session-focus).
- **Corner coach, RL driver tips:** see [Corner coach](#corner-coach-train-a-corner) and [RL driver tips](#rl-driver-tips).

**Tips and limits.** The coach works from the first lap. Corner calls need a few laps. Needs a live session. The same findings appear on the analysis pages after the session: see [Laps and analysis](laps-and-analysis.md).

## Push-to-talk

**What it is.** Hold a button on your wheel, ask a question, let go. The engineer turns your speech into text, answers from live data and says the answer on the radio. A press under 300 ms is ignored. Recording stops by itself after 10 seconds.

**Open it.** On the pit wall, in the engineer row: **Set talk button**, a microphone select and a status line.

**Use it.**

1. Click **Set talk button**. Press the wheel button you want within 10 seconds. (A keyboard key also works, for testing. **Esc** cancels.) The **x** next to it clears the binding.
2. Pick a microphone from the select. **Auto** works for most. It prefers a Logitech PRO X headset if you have one.
3. Hold the button and speak. The status line shows "Hold <wheel> button N to ask", then "listening…", then what it heard and its answer. If it did not understand, it says "Say again?".

**What you can ask.** It matches keywords. Examples:

- Gap ahead: "what's the gap", "interval", "leader".
- Gap behind: "who's behind", "chasing".
- Fuel: "fuel", "litres", "tank". It tells you laps of fuel and whether you have enough.
- Last lap: "last lap", "lap time".
- Best lap: "best", "fastest", "PB".
- Position: "where am I", "what P".
- Remaining: "laps to go", "how long", "time left".
- How am I doing: "delta", "pace", "how am I going".
- Train: "train turn five", "practice turns five to seven", "work on T3", "stop training". See [Corner coach](#corner-coach-train-a-corner).

Gap questions need a race and the cars feed ("No gaps, we're not racing." or "I don't have timing for the other cars."). With no game running it answers "No data from the car".

**Tips and limits.**

- The server reads the wheel itself, so it works while the game has focus. The browser-only path (a key, or a gamepad the server cannot see) needs that window to have focus, and a secure page (`http://localhost:8420` on the game PC).
- On Linux it reads the wheel through evdev and records through PipeWire. On Windows it reads the wheel through winmm (up to 16 devices and 32 buttons: a button above 32 cannot be the talk button) and records through WASAPI. If your saved wheel is not connected, the status says "<wheel> not found: wheel off?".
- It needs the voice service with Whisper switched on. See [Windows input](../windows-input.md) for Windows details.
- The Health page has a "Push-to-talk" check.

## Spotter

**What it is.** Spoken calls when a car is alongside: "Car left", "Car right", "Three wide", "Clear left", "Clear right", "Clear", and "Still there" every 3 seconds while the car stays. It uses its own fast channel. It jumps the engineer's queue, can interrupt a long message, ignores the quiet-in-corners rule and plays without radio static.

**Open it.** Tick **Spotter** on the [Engineer bar](#engineer-bar) (and switch the engineer on). A small indicator on the pit wall, beside **Track relative**, is a car with a bar on each side. A bar lights when a car is alongside. Its tooltip reads "Spotter off", "Clear", "Car left", "Car right" or "Three wide".

**Tips and limits.**

- Races only, with the car out of the pits.
- It needs every car's position. That means AC with the laptrace CSP app, or ACC (not yet checked in a live session). EVO and Rally do not give other cars' positions.
- It is quiet below 30 km/h and while you are in the pit lane. Cars in the pit lane are ignored.
- It is on by default once the engineer is on.

## Race pace vs the car ahead (Rival row)

**What it is.** A row on the pit wall under **Track relative**: "last lap vs <driver> P<n>" with the S1, S2 and S3 differences. Green means you were faster.

**Use it.** Nothing to click. It shows only in a race, and only when you are not leading. The engineer also says it after a race lap: "You're two tenths faster than <name> in sector two. Attack into <corner>," when you are at least 0.2 s faster in a sector. If the car ahead is quicker in every sector and pulling away by over 0.1 s a lap, it says "<name> quicker in every sector — look after your tyres." At most one call every two laps.

**Tips and limits.** It needs every car's split times. That means AC with the CSP app. EVO and others publish none, so nothing shows there.

## Strategy panel

**What it is.** A fuel and pit planner. It works out whether you finish on your fuel, and if not, when to box and how much to add.

**Open it.** On the pit wall under **Fuel**, titled **Strategy**.

**Read it.**

- If you finish: **No stop** with "to the flag", litres spare, laps spare ("tight" in yellow when under your margin) and laps to go.
- If you do not: the lap to box on ("L14", "box this lap" or "in N laps"), litres **to add**, the number of stops and the **stint laps**. The footer shows fuel per lap ("measured" from your last three laps, or "from the game") and how short you are.

**Use it.** Pick a **margin** (0, 0.5, 1, 2 or 3 laps). It is the fuel you keep on top of what the race needs. The default is 1 lap. The engineer's "box" and "fuel short" calls use the same plan, so the panel and the voice agree.

**Tips and limits.**

- Lap races count laps. Timed races count the clock and the average of your last five lap times.
- The time lost in the pits is not counted. The margin lap covers it.
- Needs a live session, best in a race.

## Tyre pressure coach

**What it is.** From the hot pressures of your last stint, it tells you the change to make to each cold pressure so the tyres land on your target hot pressure. The out lap and the first push lap are left out.

**Open it.** On the pit wall, in the **Tyres** card: a line under each wheel says "set -0.4" or "ok". On a session page, the **Pressures** card lists FL, FR, RL and RR ("-0.4 psi" or "ok", and "hot 27.1"). The advice is also said in the run debrief when you pit, and added to the phone summary.

**Use it.** On a session page set **Hot target for <car>** with a low and high psi, then **Save**. When it has no advice it says "Not enough settled laps yet: the out lap and first push lap are left out." or "No tyre pressures stored with this stint."

**Tips and limits.** The game must publish tyre pressures. The target is kept per car. The engineer's live "pressure high/low" call uses a pressure window that can only be set through the settings API.

## Session goals

**What it is.** A target for the session you are driving, with progress. There are three kinds.

- **Lap time:** a valid lap at or under a time, for example 1:52.5.
- **Consistency:** N valid laps in a row within X seconds. The two boxes show the hints "laps (5)" and "within s (0.3)".
- **Corner:** a turn that loses under X seconds in one lap. The two boxes show the hints "turn (7)" and "lost under s (0.1)".

**Open it.** On the pit wall, in the row under the header: goal chips and **+ Goal**. A compact line shows on the phone view. The session page has a **Goals** card, with a result such as "2 of 3 met".

**Use it.**

1. Click **+ Goal**.
2. Pick the kind and fill the two fields.
3. Click **Set** (or **Cancel**).
4. The chip shows progress and a tick when met. The **x** removes it ("Remove this goal").

Once a lap, the engineer says "Two tenths off your goal." when you are close. When you meet a goal it says "Goal done: one fifty-two point four." or "Goal done: three laps within three tenths." A corner goal says "Turn seven, two tenths over your goal."

**Tips and limits.** Goals are per car and track. A goal belongs to the session it was set in. You cannot set one until the game has sent data: "Start driving first: goals are per car and track." A lap time like "1:52.5" is required: "Lap time like 1:52.5".

## Session plan

**What it is.** Pick two or three things to work on before a session, from what your last session found. The coach reads the plan on the out lap ("The plan for this run. One, ... Two, ..."). The session page then says for each item whether it improved.

**Open it.** On the pit wall, the **Plan** row with a **Pick** (later **Change**) button. A plan line shows on the dashboard under the map and on the phone view. The session page has a **Plan** card.

**Use it.**

1. Click **Pick**. The panel says "Pick up to 3 from your last session" with the date, track and car.
2. Tick up to three items. A suggested set is ticked for you. If you tick a fourth, the oldest drops out. The kinds are "Grip vs the sim", "Coach's focus", "Balance", "Braking", "Track limits" and "Pressures".
3. Click **Save plan**. **Clear** removes it and **Cancel** closes the panel.
4. After the session, the session page shows a tick or cross with a measured result for each item. Use **Improved** or **Not** to overrule it. The header reads "N of M improved".

**Tips and limits.** You need a previous session on the same car and track: "No session on this car and track yet: drive one first." or "Nothing stands out from the last session." The sim-based items need a simulated lap (see [RL driver](rl-driver.md)).

## Session focus

**What it is.** One thing to work on, picked before you drive. The engineer says it at pit exit: "Focus for this session: turn five. A normal lap gives away three tenths to your best there. Halve it." The [spoken debrief](#spoken-debrief) then says whether you met it.

**Open it.** The **Focus** row in the launcher's Drive panel (see [Launchers and mods](launchers-and-mods.md)), and the **Focus for the next session** card on a track page (with a car select).

**Use it.** Click a chip. Click it again for no focus. A chip can be a target lap (a suggested time just under your best, the next [mastery](laps-and-analysis.md) level's time, or a time you type), the corner with the most free time, or a fundamental to fix such as coasting or corrections. To type your own, use the box ("Target lap, 1:52.5" with no best yet, or "Own lap, PB 1:39.4").

**Tips and limits.** A focus lasts for the first session of that car and track that ends within 24 hours. The latest pick wins. Suggestions need recorded laps: "No laps here yet. Set a target lap, or drive 3 valid laps to get suggestions." and "Corners to work on need a session here with 3 valid laps."

## Corner coach (Train a corner)

**What it is.** In practice, pick a corner, or a run of corners. The engineer then says one short, concrete thing just before you brake for it. It compares your last pass with the better of this session's best pass and your best lap. It may talk about your brake point (metres earlier or later), your minimum speed at the apex, getting on full throttle sooner, coasting, trail braking or a wide apex. One call per lap. It says "Same again" when your last pass was the best. After the pass you hear a one-line result, such as "Turn five, two tenths better," when the section time moved by 0.05 s or more. Calls finish at least 20 m before the braking point, and are dropped rather than said in the braking zone.

**Open it.** The **Train** row in the launcher's Drive panel, the **Train a corner** card on a track page, and a line on the pit wall under the Plan row.

**Use it.**

1. Choose **From corner** and **To corner**. Corners show like "T5 Big Bend (L)".
2. Press **Train**. It becomes **Change**.
3. **Stop T5** (or whichever corner) clears it.
4. By voice you can say "train turn five", "train turns five to seven" or "stop training". See [Push-to-talk](#push-to-talk).

A session focus that is a corner starts it too ("from the session focus"). A direct pick wins.

**Tips and limits.** Practice only, never in a race. It needs known corners: "No corners known here yet: drive a few laps first." Needs recorded laps and a live practice session.

## Chatty engineer

**What it is.** At chattiness **Chatty** the engineer adds short lines of encouragement and awareness: passes, the car behind, personal bests, clean laps and the flag. It says at most one every 30 seconds. It never speaks within 3 seconds of a spotter, flag, fuel, box, damage or position call. These lines are always lowest priority, and are dropped when they go stale. Normal and Minimal never say them.

**Open it.** Settings → the **Chatty engineer** card (`#/settings`). Turn it on with the chattiness select on the [Engineer bar](#engineer-bar).

**Use it.** The card is a preview. Click **Show sample lines** (then **Hide sample lines**) to read the 27 line types, grouped **Race**, **Practice**, **Qualifying / hotlap** and **Any session**. Examples: "Good pass on {name}!", "Under {t} for the first time!", "Nice and tidy, {n} clean ones." and "That's the lap!"

## Spoken debrief

**What it is.** When a session ends, the engineer tells you how it went in 20 seconds or less. It says whether you set a best lap, how you compare with the previous best and the simulated lap, the one or two corners that cost most ("Work on ..."), and the kilometres driven. It also says whether you met your [session focus](#session-focus).

A session counts when it has three or more timed laps. It ends when the game has been closed for 30 seconds, or you have been stopped in the pits or menu for over a minute. A pause is not an end.

**Open it.** Settings → the first card, **Spoken debrief**, with radio buttons **Off**, **Short** and **Full**, and a preview ("Your last session, about N s spoken."). The text also shows on the session page in the **Engineer's debrief** card, and on the pit wall as a **Debrief** bar for 15 minutes. Close it with the **x**.

**Use it.** Short is the default. **Full** adds a second thing to work on ("Then ...") and "N of M timed laps valid." The note under the text says "Sent to the voice at 21:14" or "Written at 21:14, not spoken" (the engineer is off, or no pit wall page was open).

**Tips and limits.** The text is a template filled with your facts. An optional local language model (Ollama) can reword it, but only if it is already loaded, answers within 4 seconds and keeps every number unchanged. The text is saved either way. You need the engineer on and the pit wall open to hear it.

## Session debrief (three things to work on)

**What it is.** A written debrief from a local language model on your own PC (through Ollama). It looks at your computed numbers (consistency, corner losses, coach tips) and writes three things to work on. Every number it was given is shown next to what it wrote, as facts F1, F2 and so on. Hover a line to highlight the facts it cites. If it used a number that was not in the list, you see "Numbers not in the list it was given: ... Treat them as made up." The result is saved with the session.

**Open it.** On a session page (`#/sessions/<id>`), the **Debrief** section. See [Laps and analysis](laps-and-analysis.md).

**Use it.** Press **Debrief**. The first time the model loads, which can take up to a minute ("Asking the local model…"). Press **Redo** to run it again. If it fails, you see why: Ollama not running, a timeout, or a model error.

**Tips and limits.**

- You need Ollama installed with the model pulled. The default is `gpt-oss:20b`. Set `LAPTRACE_OLLAMA` (default `http://localhost:11434`), `LAPTRACE_DEBRIEF_MODEL` and `LAPTRACE_DEBRIEF_TIMEOUT_S` (default 120) to change them. The Health page checks the model.
- Nothing leaves your PC. Needs recorded laps.

## Session summary on your phone

**What it is.** When a session ends, laptrace can send one push notification through an ntfy server. It holds the track and car, laps, best lap and personal best change, corners the coach sorted, the cold tyre-pressure change and your goals. A session ends when you have been stopped in the pits for 2 minutes, the game has been closed for 30 seconds, or 10 minutes pass with no new lap. It is off by default. While it is off, nothing is sent.

**Open it.** Settings → the **Session summary on the iPhone** card, and the **Message** card, which previews the latest session as it would be sent.

**Use it.**

1. Tick **Send a summary when a session ends**.
2. **Server:** the default is `https://ntfy.sh`.
3. **Topic:** type one, or press **Random** for `laptrace-` plus 16 random characters. Use letters, digits, `-` and `_`, up to 64.
4. **Link to:** the site address the push opens. Empty means this PC's name.
5. Press **Save**, then **Send test**.
6. On the phone, in the ntfy app, tap + and subscribe to the topic. The card prints "In the ntfy app: + → subscribe to <topic>".

**Tips and limits.** Works with iPhone and Android through the ntfy app. The link only opens when the phone can reach your PC. **Send test** works without a finished session.

## Co-driver and pace notes (AC Rally)

**What it is.** Pace notes ("left 4, 100") generated from your best run of a stage. They show on a route map and as an editable list. The co-driver reads them to you ahead of the road, in its own voice, through the pit wall's radio. AC Rally has not yet been checked in a live session, so treat this as new.

**Open it.** Stages (`#/stages`) → open a stage → the **Pace notes** panel. See also [AC Rally](../ac-rally.md).

**Use it.**

- The header reads "From your best run (1:23.4) · N notes". It adds "edited by you" or "not saved" when it applies.
- **+ Note** adds one. Each row has a distance (metres from the start), a text (up to 80 characters) and an **x** to delete it. Click a numbered mark on the map to edit its note.
- **Save** keeps your edits. **Discard changes** drops them. **Back to generated** (it asks first) throws away your edits and uses the generated notes.
- Switch the co-driver on with **Co-driver OFF** / **Co-driver ON**. Pick its voice, and how far ahead it calls: **1.5 s ahead** to **4 s ahead**. The default is 2.5 seconds at your speed.

How the notes are made: a corner note has a direction and a severity from 1 (slowest) to 6 (nearly flat), from the tightest radius. A note says "into" when the next one is under 30 m on, otherwise the distance to it. It says "caution" where you slowed far more than the radius needs on most runs.

**Tips and limits.** AC Rally only. It does not need the engineer to be on, but it does need the voice service and the pit wall page open. Calls bundle up to three notes that come due at once. They never talk over themselves. A note that can no longer be called 0.6 s before you reach it is dropped. Co-driver calls go before the engineer's messages, but after the spotter. Needs recorded runs of the stage, and a live rally session to hear it.

## RL driver tips

The coach can also speak per-corner tips from the RL driver, a simulated driver trained on your laps. An example is "T10: brake 12 m later, carry 20 km/h more to the apex". There are two sources: the RL ghost, and the RL shadow. Both only speak in coach mode, through the same queue and with the corner coach's timing. They pause while you train a corner by hand. To switch them on, see [RL driver](rl-driver.md). In the normal build the RL driver never touches the game's controls.

## After the session: corner coach on the compare page

The same ideas appear on the analysis pages. Compare two laps and the **Coach** section lists your biggest opportunities corner by corner, with a zoomed drawing of each corner, brake points and tips. Lock-ups, wheelspin, track limits, brake points, balance and consistency also have their own views. They are covered in [Laps and analysis](laps-and-analysis.md).

![The compare page corner coach with per-corner cards, zoomed track drawings and the ideal line](../images/guide/coach.webp)
*The corner coach on the compare page: one card per corner, with your line and the reference line.*

**See also:** [Live](live.md) · [Laps and analysis](laps-and-analysis.md) · [Setups](setups.md) · [RL driver](rl-driver.md) · [Settings and system](settings-and-system.md) · [Launchers and mods](launchers-and-mods.md) · [Troubleshooting](troubleshooting.md) · [Guide index](README.md)
