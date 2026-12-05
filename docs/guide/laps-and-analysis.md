# Laps and analysis

laptrace records every lap you drive, then lets you pick them apart. This page covers everything under the **Analyse** and **Achievements** menus, the Compare page you reach from Laps, and the Home page. None of it needs the game to be running: it all works on laps already recorded.

Start with [Laps](#laps-the-list), pick two laps, and open [Compare](#compare-page). Most of the other pages read the same stored laps and answer a different question: how consistent was I (Sessions), am I getting faster (Progress), how good is this lap against what the car can do (Mastery, Ratings).

## On this page

- [How laps and sessions are recorded](#how-laps-and-sessions-are-recorded)
- [Laps (the list)](#laps-the-list)
- [Filters and the Show chips](#filters-and-the-show-chips)
- [Keep whole race (other drivers' laps)](#keep-whole-race-other-drivers-laps)
- [Pick two laps: A and B](#pick-two-laps-a-and-b)
- [Share a lap with a friend](#share-a-lap-with-a-friend)
- [Compare page](#compare-page)
- [Compare charts](#compare-charts)
- [Track map and the road-scale view](#track-map-and-the-road-scale-view)
- [Ghost replay](#ghost-replay)
- [3D replay](#3d-replay)
- [Theoretical best (ideal lap)](#theoretical-best-ideal-lap)
- [Simulated lap](#simulated-lap)
- [Coach: corner by corner](#coach-corner-by-corner)
- [Corner views](#corner-views)
- [Trail braking panel](#trail-braking-panel)
- [Lock-ups and wheelspin](#lock-ups-and-wheelspin)
- [Track limits](#track-limits)
- [Brake points](#brake-points)
- [Fundamentals](#fundamentals)
- [Balance (understeer and oversteer)](#balance-understeer-and-oversteer)
- [Setup, video and RL panels on the Compare page](#setup-video-and-rl-panels-on-the-compare-page)
- [MoTeC export](#motec-export)
- [Sessions](#sessions)
- [The session page](#the-session-page)
- [Exclude, restore, delete and "Looks like a test"](#exclude-restore-delete-and-looks-like-a-test)
- [Progress](#progress)
- [Mastery](#mastery)
- [Ratings](#ratings)
- [Achievements](#achievements)
- [Tracks and the track page](#tracks-and-the-track-page)
- [Incidents](#incidents)
- [Cars and the car page](#cars-and-the-car-page)
- [Week](#week)
- [Weekly challenge](#weekly-challenge)
- [Races](#races)
- [Stages (AC Rally)](#stages-ac-rally)
- [Home](#home)
- [Kilometres driven](#kilometres-driven)
- [Corner names and turn numbers](#corner-names-and-turn-numbers)

Keyboard: press `g` then a letter to jump. `g l` Laps, `g s` Sessions, `g o` Progress, `g m` Mastery, `g i` Ratings, `g a` Achievements, `g t` Tracks, `g c` Cars, `g w` Week, `g r` Races, `g h` Home. Stages has no key.

## How laps and sessions are recorded

The server cuts the live feed into laps when the game's lap counter ticks. Each lap is one of three kinds:

- **Timed**: starts at the line. These are the laps that count.
- **Out lap**: does not start at the line (leaving the pits).
- **Partial**: recording began mid-lap, for example because the server was restarted.

A lap counts for your stats only when it is valid and timed. The **Status** column tells you why a lap is not valid: "out lap", "recording started mid-lap", "pit" (you touched the pit lane), "N tyres off track" (AC: more than two wheels out) or "invalid (game)" (the game's own flag).

Laps keep about 60 samples a second: speed, throttle, brake, gear, steering, rpm, position, and tyres off track. They also keep events (lock-ups, wheelspin, off-tracks), a tyre summary, the car's yaw (for balance) and the setup when it was captured. All of it lives in one local database file.

A **session** is a run of your laps in one game, track, layout and car with no gap longer than 15 minutes. A longer break starts a new one.

Colours on every analysis page: lap or car A is **blue**, B is **orange**, green means B gains time, red means B loses time, and the ideal or racing line is dashed yellow.

All four games record laps: AC, EVO, ACC and AC Rally. ACC and AC Rally have had little or no real driving so far, so treat their numbers with care. Things that differ per game are noted in each section.

## Laps (the list)

**What it is.** Every recorded lap, grouped into one table per track and car. The heading reads "Track · Layout — Car · GAME · n laps", with a **progress** link (rally groups also get **Stage runs**). Click the track name to open its track page.

**Open it.** **Analyse → Laps**, `#/laps`, `g l`.

![Laps list grouped by car and track with the A and B pickers and the filters](../images/guide/laps.webp)
*The Laps page: filters on top, A and B buttons on every row, and quick links on the right.*

**Use it.** Columns are the **A** and **B** buttons, **Driver**, **Lap**, **Time**, **Sectors** (when the game gives splits), **Status**, **When**, and links. Invalid laps are dimmed. Other drivers' laps and imported laps are tinted. Badges:

- **PB**: your personal best.
- A trophy: race winner. A lightning bolt: fastest lap by another driver. A small circle: kept with the whole race.
- **shared**: imported from a friend's lap file.
- **sim**: a lap driven by the RL driver in its simulator (see [rl-driver.md](rl-driver.md)).

The page loads up to 1000 laps. With no laps yet it says "No laps yet" and offers the **Import lap…** button.

## Filters and the Show chips

**Open it.** Top of the Laps page.

**Use it.**

- **Track** and **Car**: pick one. The car list follows the track you chose.
- **When**: **Any time**, **Last 7 days** or **Today**.
- **Other drivers**: show laps kept from other cars (on by default).
- **Show excluded (n)**: also show laps from sessions you [excluded](#exclude-restore-delete-and-looks-like-a-test).
- A counter on the right shows "N of M laps".
- **Show** chips: **Pit/out** (out laps, pit-lane laps, laps recorded from mid-lap), **RL driver** (laps the RL driver drove) and **Invalid** (cut, off track, or invalidated by the game). All three are hidden by default. Click a chip to show those laps. Each chip carries a count of what it hides and only appears when it hides something or is switched on.

**Tips.** Your choices are remembered in the browser. The same Show chips appear on the session page and on the Incidents page, and the choice is shared between them.

## Keep whole race (other drivers' laps)

**What it is.** Besides yours, laptrace can keep other cars' laps (AI or online drivers) from the game's car list. By default it keeps only the fastest valid lap per car and track, plus the race winner's laps. Kept laps are marked with the trophy, bolt or circle badge, and you can compare against them with **vs fastest driver**.

**Use it.** Tick **Keep whole race (all cars)** on the Laps page to store every lap of every car. That is about 30 MB per race, so it is off by default.

**Tips and limits.**

- It needs the game's car list. In AC that comes from the laptrace in-game app (the CSP app, see [launchers-and-mods.md](launchers-and-mods.md)). ACC and EVO give only the player's position, so no winner name.
- Other drivers' laps never become your personal best, your ideal lap or your sim lap.
- It collects while you race, then you analyse the laps afterwards.

## Pick two laps: A and B

**What it is.** The way into the Compare page.

**Use it.** Click the small **A** and **B** buttons on two rows (they must be the same car and track). A bar reads "Pick two laps of the same car and track:" with chips for A and B. When both are set, a **Compare** button appears.

Rows also carry quick links:

- **vs best**: this lap against your personal best.
- **vs ideal** and **vs sim**: on your PB row only, not for rally.
- **vs fastest driver**: your lap against the fastest other driver's.
- **vs <driver>**: your lap against a friend's shared lap.
- **▶ Watch**: on laps the RL driver drove (see [rl-driver.md](rl-driver.md)).
- **⤓**: download the lap as a file.

The session page, track page and rally stage page use the same idea.

## Share a lap with a friend

**What it is.** Any lap exports as one file named like `<track>-<car>-<driver>-<time>.laptrace.json.gz`. It holds every sample, the lap and sector times, and the setup when it was captured.

**Use it.**

- Click **⤓** on a lap row to download it.
- A friend clicks **Import lap…** in the Laps page header ("Add a friend's .laptrace.json.gz file"). Several files at once are fine.
- The lap appears under the same car and track with the driver's name and a **shared** badge. Your laps gain a **vs <driver>** link that opens the normal Compare page.

**Tips and limits.** Both of you need the same car and track for the comparison to line up. A shared lap never becomes your PB, live reference or ideal lap. Importing the same file twice keeps one copy.

## Compare page

**What it is.** Two laps side by side: sector table, synced charts, track map, ghost replay, a corner-by-corner coach, brake points, fundamentals and more.

**Open it.** Pick A and B and press **Compare**, or follow any **vs ...** link. The address is `#/compare/<lap A>/<lap B>`. Two special forms exist: `#/compare/ideal/<lap>` (A is your [theoretical best](#theoretical-best-ideal-lap)) and `#/compare/sim/<lap>` (A is the [simulated lap](#simulated-lap)). The breadcrumb reads "Laps › Compare", or "Sessions › Session › Compare" if you came from a session. The nav keeps **Laps** highlighted.

![Compare page: sector table, time delta chart, speed chart and track map](../images/guide/compare.webp)
*The top of the Compare page: sector table, delta and speed charts, and the track map with Play controls.*

**What you see first.**

- Title: track and layout. Subtitle: the car.
- A legend with chips "A #lap · time" and "B #lap · time" and a big "B ±x.xxx s": green if B is faster, red if slower.
- A sector table with rows A, B and "B − A" for each sector and the lap.
- A link "Compare lap B with your theoretical best".
- Download links for [MoTeC](#motec-export) and, in AC, a ghost button (see [launchers-and-mods.md](launchers-and-mods.md)).

**Tips and limits.**

- AC gives no sector splits on a session's first lap. laptrace estimates them from the other lap's sector lines and marks them with "≈".
- EVO gives no sector index, so the table says "Sector times unavailable for one of these laps."
- An ideal or sim lap as A has no setup, lock-up, MoTeC or video data.
- With only one valid lap you can still use **vs sim** and **vs ideal**.

## Compare charts

**What it is.** Six charts against distance: **Time delta (s)** (above zero means B is behind A), **Speed (km/h)**, **Throttle (%)**, **Brake (%)**, **Steering** and **Gear**. Lap A is blue, lap B orange.

**Use it.**

- Hover any chart. A card shows A, B and "B − A" at that point, and the cursor on the track map, the road-scale view and the videos follows.
- Drag across any chart to zoom. Double-click to reset. The zoom is shared by all charts.
- Clicking a corner card, a brake-point row, an ideal-strip cell or a sim-corner row zooms the charts to that spot.

**Tips.** For EVO laps, a picker "EVO's MoTeC log (…): N more channels" with an **Add chart** button adds EVO's own channels (suspension, tyre temperatures, wheel speeds and so on) as extra synced charts. See [MoTeC export](#motec-export).

## Track map and the road-scale view

**What it is.** A top-down map of lap A's line, painted green where B gains time and red where B loses it. A marker follows your chart cursor and a square marks the start/finish. The legend reads "B gaining, B losing, start/finish, hover to follow on the charts".

**Overlays**, each with its own legend line under the map:

- **Lock-ups** (circle) and **wheelspin** (triangle), with counts for A and B.
- **Track limits** (a cross), with counts for A and B.
- **Brake points**: a filled diamond for the best lap, a hollow one for lap B.
- An **Ideal line** checkbox: the game's own ideal racing line, dashed yellow. It only shows when the game has one for the track.

**At the cursor — road scale.** Under the map, a zoomed view of the real road around the point you are hovering. Both laps are drawn on it, with the same lock-up, track-limit, brake-point and ideal-line overlays.

## Ghost replay

**What it is.** Both cars run on lap A's clock, so the gap between them is real. They show as dots on the track map and the road-scale view, and as the two screen recordings when you have them (see [video-and-obs.md](video-and-obs.md)).

**Use it.** At the top of the map column:

- **▶ Play**, then **❚❚ Pause** and **▶ Resume**, and **■** to stop.
- Speed buttons **0.25×**, **0.5×**, **1×**, **2×**, **4×**.
- **Space** plays and pauses. It starts from the point you are hovering on a chart or the map, else from the start of the zoomed range. Play runs over the zoomed range.
- A clock readout shows the time.

**Tips.** You can link straight into a replay: add `?play=2&at=1800&pause` to the Compare address (speed, start point in metres, start paused).

## 3D replay

**What it is.** Any recorded lap rebuilt in 3D, with a second lap as a ghost if you want one. Your car is orange and the ghost is see-through blue. It is a generic GT car built by laptrace, not a model from any game. The scene has a sky, grass, kerbs and gravel at the corners, and shadows.

**Open it.** On the Compare page, the **3D replay** button in the header (lap B, with lap A as its ghost). The **3D** section on that page has **Show** for a small view that follows your cursor and the ghost replay, and **Full page**.

**Use it.**

- **Play**, the scrub bar and the speed (0.1× to 2×).
- Cameras: **Chase**, **Top**, **Trackside** and **Orbit** (drag to turn, wheel or pinch to zoom).
- **Ghost** picks the second lap. **Same time** runs both on one clock, so the gap is real. **Same place** keeps the ghost beside you to compare lines.
- The racing line can show speed, gain and loss (with a ghost), or be off. **Pedals** marks where the brakes go on and where you are back to full throttle.
- **Quality: high / low.** Low turns the sun shadows off. Use it if a phone or tablet stutters. The browser remembers it.
- Keys: Space plays and pauses, ← and → jump 2 seconds, C changes camera.

**Tips and limits.** The lap needs position samples. Roll and dive are estimated from the g-forces. Kerbs and gravel are placed from the corner list, so they are scenery, not a survey of the track.

## Theoretical best (ideal lap)

**What it is.** Your ideal lap is the fastest time through each mini-sector, stitched from different valid laps of that car and track. It tells you how much time you left on the table.

**Open it.** The **Theoretical best** section of the Compare page, `#/compare/ideal/<lap>`, a **vs ideal** link on your PB row, on the Sessions page, or **Best vs ideal** on Home.

**What it shows.**

- **Ideal lap**: best of N mini-sectors over M valid laps.
- **Best sectors**: from the game's own sector splits.
- **Personal best**: "x.xxx s left on the table" or "already ideal".
- **This lap (B) vs ideal**.
- A strip of cells, one per mini-sector. Darker red means more time lost against the best. Click a cell to zoom the charts there. The tooltip names the lap that set that best.

**Tips and limits.** It needs at least one valid lap and is not offered for rally. Other drivers' laps and shared laps are not used.

## Simulated lap

**What it is.** A lap computed from the car's own limits, learned from your valid laps. On the Compare page it appears as lap A (`#/compare/sim/<lap>`), with a section showing **Sim lap**, **Personal best**, **Ideal lap**, **This lap (B) vs sim**, and a per-corner table with the columns **Corner**, **Grip used**, **Lap B**, **Sim**. A sim lap that goes off the road shows "DNF".

It is also the yardstick behind [Mastery](#mastery), [Ratings](#ratings), the [Week](#week) page and the [Tracks](#tracks-and-the-track-page) table. How it is built is in [rl-driver.md](rl-driver.md).

**Tips.** It needs a few valid laps. Not offered for rally.

## Coach: corner by corner

**What it is.** A rule-based driving coach on the Compare page. The section is called "Coach — lap B (#n) against <lap A name>, corner by corner". It lists "Biggest opportunities", the three corners where B loses the most (over 0.05 s), then up to two corners where B gains. Each is a card.

**A card shows.**

- The corner name ("Turn n" or a real name), direction, apex distance, and "loses/gains x.xx s".
- A facts line: braking point, minimum speed, where you are back to full throttle, each against the reference.
- Technique facts: line (turn-in, apex, exit, road width), trail-braking distance, steering corrections, throttle lifts on exit.
- The corner's **Wheels** events, the **Balance** reading, and how far inside the ideal line you were at the apex.
- Up to three plain tips, for example "You start braking 14 m earlier than the reference. Brake later." If B is the quicker lap there, it says "B is quicker here; keep doing what you did."
- A [trail braking panel](#trail-braking-panel).

Click a card to zoom the charts to that corner.

**Tips and limits.** It needs two different laps ("Pick two different laps to get coaching."). Line facts need the road edges, which come from the game's AI line in AC and are approximated from your driven laps in EVO and ACC.

## Corner views

**What it is.** Beside each Coach card, a zoomed top-down picture of the real road through the corner. You drive up the screen. Lap A is blue, lap B orange. Ringed dots mark braking points ("A brakes", "B brakes"). Dashed lines mark lap A's turn-in, apex and exit. The ideal line can be added.

**Use it.** Mouse wheel or **+** / **−** to zoom, drag to pan, click a corner's text to zoom the charts.

**Tips.** In AC the road comes from the AI line. ACC and EVO use an approximate road built from your driven laps and label it "approx".

## Trail braking panel

**What it is.** Inside each Coach card: a chart of how the brake was released toward the apex (brake % solid, steering dashed), two g-g plots (one for A, one for B: braking down, turning right, redder means more brake), and a table with rows **Peak brake**, **Time to peak**, **Brake at turn-in**, **Release**, **Release rate (max)**, **Release jerk** and **Brake + steer**, for B and A. A one-line verdict follows, such as "Braking and release close to the reference."

**Tips.** It needs brake, steering and speed samples.

## Lock-ups and wheelspin

**What it is.** laptrace compares each wheel's rim speed with the car's speed. A wheel nearly stopped under braking is a lock-up. A wheel faster than the car under throttle is wheelspin. They show as circle and triangle markers on the map and road-scale view, in the Coach cards' **Wheels** line and on the [Incidents](#incidents) page. A typical entry: "FL lock-up 0.30 s at 182 km/h". The engineer also calls repeated lock-ups live (see [coaching-and-engineer.md](coaching-and-engineer.md)).

**Tips and limits.** It needs the game's per-wheel speeds, which AC, ACC and EVO publish. Laps recorded before detection existed, or without wheel data, show "not measured".

## Track limits

**What it is.** Every excursion beyond the track limit.

**Where.** Cross markers on the Compare map ("track limits · A: n · B: m"), a **Track limits** card on the session page, and the [Incidents](#incidents) page. The session card lists corners by how often you cut them ("Turn 7: 4 of 9 laps") with a bar and lap links like #3 and #5 that open a Compare against the session best. Tooltips give details such as "4 wheels off, 0.40 s at 121 km/h". A map shows crosses with labels like "T7 ×4", and a note counts excursions "not placed at a corner".

**Tips and limits.**

- AC counts more than two wheels out.
- ACC and EVO publish no tyres-out count, so there only the game's own lap-invalid flag marks a cut.
- On the Incidents page EVO also measures the car's centre more than 1.3 m past the game's track edge.
- Older laps get their excursions rebuilt from the stored samples.

## Brake points

**What it is.** For each corner, where lap B first goes on the brake (brake above 10%), in metres before the apex and before turn-in, plus peak brake, against the same corner of the best lap or of lap A. It also shows the time gained or lost from that first brake point to the next apex.

**Open it.** The **Brake points** section of the Compare page, with diamond markers on the map.

**Use it.**

- The dropdown "Lap B (#n · time) against" switches the reference between **Best lap** and **Lap A**.
- Columns: **Corner**, then **Before apex**, **Before turn-in** and **Peak brake** for the reference and for lap B, **Braked** ("14 m early", "6 m late", "same point", "no braking (best lap does)") and **To next apex** ("loses 0.12 s", "gains 0.05 s", "even").
- Click a row to zoom the charts.
- Filled diamond is the reference, hollow is lap B. If B is the best lap itself, it is measured against lap A, or shown alone as "This lap".

**Tips.** It uses the shared [corner list](#corner-names-and-turn-numbers) and needs brake samples. The same table appears in the RL driver tips panel, see [rl-driver.md](rl-driver.md).

## Fundamentals

**What it is.** A health check of the basics: coasting, full-throttle share, throttle lifts and stabs, brake release, sharp brake releases and mid-corner steering corrections. It ends with a **Fix this first** list and a per-corner table (**Coasting**, **Throttle lifts**, **Brake release**, **Sharp**, **Steering corrections**; orange means it stands out).

**Where.** A **Fundamentals** card on the Compare page (lap A beside lap B) and on the session page (the session average beside the best lap).

**Definitions (shown on the page).** Coasting leaves out gear changes and foot-moving under 0.1 s. A lift is a drop of 15% or more with the pedal back on within 1.5 s. A sharp release lets go of 60% or more within 0.1 s.

**Tips and limits.** It needs a full timed lap with pedal data. The session average uses laps no more than 7% slower than the best.

## Balance (understeer and oversteer)

**What it is.** laptrace compares the car's yaw rate with what your steering asks for and labels each corner phase **pushing** (understeer), **neutral** or **loose** (oversteer).

**Where.** A "Balance" line in each Coach card, and a **Balance** card on the session page: a table of Turn by **Entry**, **Mid-corner** and **Exit**, with readings like "pushing 3/5, loose 1/5". The Setups page uses the same data for its handling hints, see [setups.md](setups.md).

**Tips.** It needs yaw-rate readings. Older laps show "No yaw-rate readings stored with these laps".

## Setup, video and RL panels on the Compare page

These sit on the Compare page but belong to other guide pages.

- **Setup** (bottom of the page): the difference between the two laps' setups, a table of "Setting / A / B" with "N settings changed, M the same", and an "In-car (end of lap)" table (brake bias, TC, ABS, engine brake). It needs the laptrace in-game app in AC, else it says "No setup recorded for these laps". Hidden for ideal and sim laps. See [setups.md](setups.md).
- **Video panel** (between the header and the charts): two synced screen recordings with **Sync −50** and **+50** buttons, or "No screen recording for these laps" with a **Video setup** link. See [video-and-obs.md](video-and-obs.md).
- **RL driver tips** and the **RL shadow** panel (under Coach). See [rl-driver.md](rl-driver.md).

## MoTeC export

**What it is.** Download a lap or a session as a MoTeC i2 log, to open in i2 Pro or Standard.

**Use it.**

- On the Compare page header: **MoTeC A .ld** and **B .ld** download one real lap each.
- On the session page header: **MoTeC .ld + .ldx** gives one `.ld` with every lap and a `.ldx` with one lap marker per lap. Save both in the same folder.
- The files use EVO's own header layout at 60 Hz. They are not offered for the ideal or sim lap.

**In the other direction.** For EVO laps, laptrace finds EVO's own MoTeC log (read-only) and offers its extra channels as added charts on the Compare page: "EVO's MoTeC log (both laps): N more channels", a dropdown and **Add chart**.

**Tips and limits.** Export works for every game. The extra channels only exist for EVO laps whose EVO log is found. Set `LAPTRACE_EVO_MOTEC` to point at EVO's MoTeC folder if it is not in the default place (it follows `LAPTRACE_EVO_SAVED`). More about what is in EVO's files: [../evo-setups.md](../evo-setups.md).

## Sessions

**What it is.** One row per session (your laps only).

**Open it.** **Analyse → Sessions**, `#/sessions`, `g s`.

![Sessions list with best, average and spread per session](../images/guide/sessions.webp)
*The Sessions list. The yellow line under a row is the "Looks like a test" prompt.*

**Use it.** Columns: **When**, **Track — car** (with the game), **Laps** (valid / all), **Best**, **Average**, **Std dev**, **Length**, and an **exclude** (or **restore**) button. Best, average and std dev use valid timed laps only. Click a row to open it. **Show excluded (n)** brings back excluded sessions. The **Progress over time** button opens [Progress](#progress).

## The session page

**What it is.** Everything about one run of laps.

**Open it.** Click a session row, `#/sessions/<key>`. The breadcrumb reads "Sessions › <day>" (or "Races › …" from the Races page). Header links: **Track** (the track page), **Progress**, and **MoTeC .ld + .ldx**.

![One session: stat boxes, engineer's debrief and the lap-times chart](../images/guide/session.webp)
*A session page: stat boxes, the engineer's debrief and the lap-times chart.*

**Stat boxes.** **Laps** (valid / all), **Best** (with "your best ever", or "best ever X" and the difference), **Sim lap**, **Average** (± vs best), **Std dev**, **Setups** (how many, "changed during the session").

**Sections, in page order.**

1. Spoken debrief and **Engineer's debrief**, session goals, session plan: see [coaching-and-engineer.md](coaching-and-engineer.md).
2. **Lap times**: lap times in order, valid dots filled and invalid hollow, with "best" and "average" lines and a trend line. Out and partial laps are left out. Hover shows "Lap n: m:ss.mmm (reason)".
3. **Consistency**: see below.
4. **Corner by corner**: see below.
5. **Fundamentals** and **Balance**: see above.
6. **Debrief**: a written summary from a local model, with a **Redo** button (see [coaching-and-engineer.md](coaching-and-engineer.md)).
7. **Track limits**: see above.
8. **Fuel and tyres**: see below.
9. **Pressures**: see [coaching-and-engineer.md](coaching-and-engineer.md).
10. **Laps** table: see below.

### Corner by corner (consistency per corner)

Every corner on every valid lap is timed and judged. A "slow vs" dropdown picks the reference: **your best ever** or **fastest other driver**. Columns: **Corner**, **At**, **Your best**, **Average** (with its cost), **Spread (std)** with a bar, **Brake point ±**, **Min speed**, **vs ref**, and a **Verdict** of **Inconsistent**, **Slow** or **OK**.

A summary sentence adds it up: "an average lap loses x.xx s to your best time through each one", and names the least consistent corners.

- **Inconsistent**: spread of at least 0.08 s and 1.5 times your typical corner's, or a braking point that moves 12 m or more (needs 3+ laps).
- **Slow**: consistent, but your best through the corner is 0.08 s or more behind the reference.

It needs two or more valid laps. "Slow vs fastest other driver" needs another driver's lap stored.

### Consistency card (free time)

For each corner, how much a normal lap gives away to your best through it in the same session. "Free time" is the median minus the best. A stat row shows **Free time**, **Lap time std dev** and **Normal lap**. The top three corners are named in words ("Turn 4: a normal lap loses 0.21 s here to what you did on lap 6."). A table lists **Corner**, **Free time**, **Normal**, **Best** (with a "lap n" link that opens Compare against a normal lap), **Spread**, **Each lap** (a mini chart) and **Trend** (faster or slower through the session). Corners run from one braking zone to the next, so the corner times add up to the lap time. The same card is on the [track page](#tracks-and-the-track-page).

It needs three valid laps. Out, partial and invalid laps, and laps more than 10% slower than the median, are left out.

### Fuel and tyres

A fuel-left chart ("About x.xx L per lap.") and per-wheel trend charts (FL, FR, RL, RR) for **Pressure at the end of each lap**, **Highest core temperature**, **Wear at the end of each lap (100 = new)** and **Highest brake temperature**. Only charts with data for two or more laps are drawn. Fuel comes from the laptrace in-game app in AC ("No fuel readings stored with these laps" otherwise). Tyre data exists only for laps recorded after tyre capture was added.

### Laps table

Columns: **Lap**, **Time** (the fastest is marked "best"), **vs best**, **Sectors**, **Status** ("out lap", "partial (recording started mid-lap)", "valid", or the invalid reason), **Fuel left**, **Used**, **Setup** (#n, "(changed)"), and links **vs best**, plus **vs ideal** and **vs sim** on the best lap. The [Show chips](#filters-and-the-show-chips) work here too.

## Exclude, restore, delete and "Looks like a test"

**What it is.** Ways to keep junk out of your stats.

**Exclude.** Keeps the laps stored but leaves them out of your PB, ideal lap, progress, mastery, ratings, achievements, weekly numbers, goals and the track page. It is reversible. Use the **exclude** button on a Sessions row, or **Exclude from stats** on the session page; **Restore** (or **restore**) undoes it. An excluded session shows "Excluded: these laps do not count in your best, ideal lap, progress, goals or any other stat." The **Show excluded (n)** checkbox on Laps and Sessions lists them. Kilometres driven still counts them, shown apart.

**Delete.** **Delete…** on the session page removes the session's laps, its race-log entry and its goals for good. The confirm says "Delete this session for good?" and that the nightly backup keeps a copy for 14 days (see [settings-and-system.md](settings-and-system.md)).

**"Looks like a test".** Under a Sessions row you may see "Looks like a test: <reason>. Exclude it from stats?" with **Exclude** and **Keep** buttons. **Keep** stops asking for that session. Reasons: "no valid lap", "no timed lap", "only 1 timed lap" or "only N timed laps" (fewer than 3), "N of M laps are out or partial laps", "race left early", "recording paused part-way". A session that holds the car/track PB is never suggested. Nothing is excluded without your click.

## Progress

**What it is.** Whether you are getting faster, one car and track at a time.

**Open it.** **Analyse → Progress**, `#/progress`, `g o`; or a **progress** link on the Laps, session and track pages (this opens it for that car and track).

![Progress page with the lap-times-per-session chart](../images/guide/progress.webp)
*The Progress page for one car and track. This one has a single session, so it asks you to drive another day.*

**Use it.** Pick a car and track in the dropdown (it shows the session count). You get:

- Stat boxes **Sessions** (valid laps), **PB**, and **First → latest best**.
- A headline such as "-1.6 s over 3 sessions, most of it in sector 2 (-0.9)". Changes under 0.05 s count as no change.
- **Lap times per session**: lines for "PB so far", "session best" and "session average". Click a best to open that session.
- **Where the time came from**: a table by **Sector** (or **Part of the lap**, in thirds, when there are no splits) with **First**, **Latest** and **Change**. It compares the best lap of your first session with the best of the latest.
- A **Sessions** table, with a "new PB" mark.

**Tips and limits.** Your own laps only. It needs two or more sessions for a trend. Without sector splits or position data the change cannot be split up.

## Mastery

**What it is.** A level for each car and track, from your PB measured against a reference: Kunos' special event times (AC), AC's AI at 100%, a target you type, else your own [simulated lap](#simulated-lap). Plus a list of milestones. The references and how to set them: [mastery-and-ratings.md](mastery-and-ratings.md).

**Open it.** **Achievements → Mastery**, `#/mastery`, `g m`. Home also shows "Closest to the next level" and "Latest milestones", and the track page has a "Level per car".

![Mastery page: levels table and milestones](../images/guide/mastery.webp)
*Mastery: a level and progress bar per car and track, then your milestones.*

**Levels table.** **Track**, **Car**, **Level** (a chip: Rookie, Club, Pro, Alien, or "No level yet"), a progress bar, **To next level** ("0.31 s to Pro", "Top level", "n more valid laps for a level", "Pro pace: half your laps within 1% for it"), **PB**, **Measured against** ("Kunos gold 1:26.000", "AI 100 % 1:32.400", "Your target 1:30.000", "Self (simulated lap) 1:31.200"; hover for the three level times), **PB / ref**, **Consistency** ("7 of 9 laps within 1%") and a **Reference…** button to type a target or measure the AI.

**The rules (printed on the page).**

- Kunos: Club = bronze, Pro = silver, Alien = gold.
- AI at 100% or your target: Club up to 104%, Pro up to 101.5%, Alien at or under it.
- Self (your simulated lap), after 15 valid laps: Club up to 104%, Pro up to 101% with half your latest 20 laps within 1% of the PB, Alien at or under it. It learns from your laps, so a level can drop.
- Consistency is your latest 20 valid laps within 1% of the PB.
- Excluded sessions are left out.

**Milestones.** First lap at a track, a new PB (one per session), whole-second PBs ("First lap under 1:53"), kilometres in a car (100, 250, 500, 1000, 2500, 5000 km), a race win, a podium, and a clean race (3+ laps with no track limits, lock-ups or contact). Each links to its session, track or race. Tick **Add milestones to the iPhone session summary** to send them with your phone notifications (needs the session summary on in Settings, see [settings-and-system.md](settings-and-system.md)).

## Ratings

**What it is.** Three numbers, recomputed from your stored laps and races every time you open the page.

**Open it.** **Achievements → Ratings**, `#/ratings`, `g i`. Home has a **Ratings** card, and the track page and EVO car details show a line such as "Pace 1830 · 2 races, +97".

- **Race rating**: an Elo-style number against the AI. It starts at 1500. There is a chart per race and a **Races** table (**Result**, **Laps**, **AI strength**, **Change**, **Rating**), one rating overall and one per class. Races under 2 laps do not count. The source is EVO's results files (every driver) or else your own race log (your position only). AC and ACC races assume 90% AI strength; EVO's saved value is used when known.
- **Pace rating**: 0 to 3000. Each session's best lap is scored against the same reference as Mastery: its Alien time is 2500, Pro 2000, Club 1250, 250 points per percent beyond (see [mastery-and-ratings.md](mastery-and-ratings.md)). Newest sessions weigh most. A car and track count once they have a mastery level. It shows per car and track plus a kilometre-weighted overall.
- **Safety**: grade A to D from incidents per 10 km over your last 200 km. Track limits count 1, a lock-up 0.5, a spin or big moment 2, contact in a race 4, a penalty 2. Grade A is under 2, B under 4, C under 8, D above. No grade until 20 km. A spin means speed down 40% or more within 2 s from over 60 km/h with the brake off.

A collapsible **How is this computed?** shows the formulas. Excluded sessions count for none of them. Race rating needs recorded races.

## Achievements

**What it is.** 53 achievements in 9 categories, each shown as a tile that is earned (with the date, what earned it and a link to the session, races or ratings) or locked (with a bar such as "29 / 50 laps").

**Open it.** **Achievements → Achievements**, `#/achievements`, `g a`. Home shows "Achievements · n of 53" with the latest earned and the nearest to earn.

**Categories.**

- **Distance**: 100 to 10,000 km; 50 to 5,000 valid laps.
- **Explorer**: 3, 10, 25 tracks; 3, 10, 25 cars.
- **Pace**: a new PB, 10 and 50 PB sessions, a PB under a whole second, ten times.
- **Mastery**: reach Club, Pro, Pro on 5 car/tracks, Alien, Alien on 3.
- **Racing**: finish 1, 10, 50 races; a podium, 10 podiums; a win, 10 wins; a podium in 5 cars; gain 5 places.
- **Clean**: a clean race, 5 clean races, 10, 25, 50 valid laps in a row.
- **Ratings**: race rating 1600 and 2000; pace 1250, 2000, 2500; safety B and A.
- **Habits**: 3, 7, 14 days running; 30 laps in a session; an hour in one session.
- **Focus**: meet 1 or 5 session focuses (see [coaching-and-engineer.md](coaching-and-engineer.md)).

**Use it.** Tick **Push new achievements to the phone** to send them with the session summaries (needs those on in Settings). With the chatty engineer on, the engineer also says a new one aloud.

**Tips.** Everything is computed from stored data, with excluded sessions left out. Ratings and streak achievements keep what you reached; mastery ones follow your current level.

## Tracks and the track page

**What it is.** Every track you have driven, and for each one the best lap of every car side by side.

**Open it.** **Analyse → Tracks**, `#/track`, `g t`, or click a track name on the Laps or session pages.

**The list.** **Track**, **Game**, **Cars**, **Laps**, **Distance**, **Last driven**.

**The track page** (`#/track/<game>/<track>/<layout>`). A star (★) marks the track as a favourite for the launchers, and an **Incidents** button opens [Incidents](#incidents). The subtitle reads "GAME · x.xx km lap · n cars · N km driven". It holds:

- Your ratings for the track.
- A **summary table**, one row per car: a checkbox (show on the charts) with a colour swatch, **Car**, **Best**, **Gap**, **Ideal**, **Sim**, **Sectors**, **Top speed**, **Min speed** (the three slowest corners), **Laps**, **Distance**, **Last driven**, and **A** / **B** buttons with a **Compare** button to put two cars' best laps against each other.
- "Focus for the next session" and "Train a corner": see [coaching-and-engineer.md](coaching-and-engineer.md).
- "Level per car": see [Mastery](#mastery).
- **Best laps overlaid**: the shared charts (time to the car, speed, throttle, brake, gear) with a map of turn numbers, one colour per car, hover linked.
- A **Corners** table: time through each corner per car, fastest in green, with minimum km/h. Click a row to zoom the charts.
- The **Consistency** card (see [The session page](#consistency-card-free-time)).

**Tips and limits.** "Best" is your fastest valid lap in each car, with excluded sessions left out. It needs a valid lap per car for the overlay. If there is no corner list yet it says "No corner list for this track yet."

## Incidents

**What it is.** Every off-track, lock-up, wheelspin and spin on every lap at one track, as a heatmap.

**Open it.** The **Incidents** button on a track page, `#/incidents/<game>/<track>/<layout>`. It is not in the menus.

![Incidents page: kind chips, the heatmap on the track map and your problem corners](../images/guide/incidents.webp)
*Incidents at one track: where they happen and which corners repeat.*

**Use it.**

- Kind chips with counts: **Off track**, **Lock-ups**, **Wheelspin**, **Spins/moments**. A spin or moment means under 60% of your best lap's speed there for half a second or more: a spin, a stop or a big moment.
- Selects: **Car** (**All cars**), **Session** (**All sessions**), **Period** (**All time**, **Last 90 days**, **Last 30 days**, **Last 7 days**), plus the **Pit/out** and **RL driver** chips.
- **Where it happens**: the heatmap on the track map. Click a corner in the lists to find it on the map.
- **Your problem corners**: corners hit on two or more laps, with a bar for the share of laps, counts, and lap links that open Compare against your best.
- **Every corner**: a table with **Corner**, **Laps**, a column per kind, and lap links.

**Tips.** A footnote explains how "off track" is judged per game; see [Track limits](#track-limits).

## Cars and the car page

**What it is.** Every car you have driven, and for each one a page showing that car on every track it ran.

**Open it.** **Analyse → Cars**, `#/cars`, `g c`. Car names on the Laps groups and in the Compare header open the car page, and so do the cars in search (Ctrl-K).

![Cars page: a tile per car with its picture, laps, distance, tracks and level](../images/guide/cars.webp)
*Cars: a tile per car, newest first.*

**The list.** A tile per car, newest first: the game's picture of the car, the game and class, **Laps**, km, **Tracks**, time driven, your best [mastery](#mastery) level and when you last drove it. **Compare two cars** opens [car compare](setups.md#compare-cars).

**The car page** (`#/car/<game>/<car>`). The subtitle reads "GAME · class · year · first driven …, last …". It holds:

- A summary: laps, distance, time driving, tracks, sessions, races (wins, podiums, left early) and incidents per 10 km, your [ratings](#ratings) line, and the game's own car data (EVO from the game files, AC from `ui_car.json`; ACC has none).
- **Tracks**: one row per track with **Best** (opens the lap against its ideal), the car's **Rank of your cars** there, the **Fastest other car** and the gap (opens the two best laps in Compare), **First session → PB** (opens [Progress](#progress)), **Spread**, **Sessions**, **Laps**, distance, **Setups** (opens [what each setup change did](setups.md#what-each-setup-change-did)), **Incidents** (opens [Incidents](#incidents)) and **Last driven**.
- **Progress over time**: each session's best as a percentage off the PB, one line per track. It needs two sessions with a valid lap at the same track.
- **Mastery**: level, to next level and consistency per track, and the car's milestones.
- **Recent sessions**, each linking to its [session page](#the-session-page).
- **Compare** (top right) opens [car compare](setups.md#compare-cars) with this car as A.

![Car page: one car on every track with its best laps, ranks and progress](../images/guide/car.webp)
*A car page: the summary, then the car on every track it ran.*

**Tips and limits.** Your own laps only, with excluded sessions left out. A car is the game plus the car name the laps carry, so the same car in two games shows twice.

## Week

**What it is.** A summary of one week of driving, Monday to Sunday, with excluded sessions left out.

**Open it.** **Analyse → Week**, `#/weekly`, `g w`. Use the "← earlier week" and "later week →" arrows to move. The title reads like "Week of Nov 30 – Dec 6".

**What you get.**

- Stats: **Sessions**, **Laps** (valid), **Time driven**, **Distance**, **PBs set**.
- **Progress per car and track**: Sessions, Laps, Time, **Best** (links to vs sim), **Against PB before** ("new PB −0.4" or "first time"), **Sim lap**, **Consistency** ("±0.21 s, steadier than ±0.30 s").
- **Corners that improved most** (against your best before the week) and **Corners still costing the most** (against the simulated lap). Top three per car and track, with a 30 ms threshold.
- **Goals** (met and set, see [coaching-and-engineer.md](coaching-and-engineer.md)), a **Races** table, a **Sessions** list and an **Earlier weeks** table.

**Tips.** It uses your browser's time zone to decide where a day ends.

## Weekly challenge

**What it is.** Each Monday laptrace picks one car and track for you, with a target time.

**Open it.** **Achievements → Weekly challenge** (`#/challenge`, past weeks open), the **Weekly challenge** card at the top of Home, and a tile in the EVO and AC launcher rows.

![Weekly challenge page: car and track, target, best this week and laps this week](../images/guide/challenge.webp)
*Achievements → Weekly challenge: the same card as on Home.*

**Use it.** The card shows the car and track, a reason line, **Target**, **Best this week** (against the target), **Laps this week** ("PB was …"), a progress bar from your PB to the target, and "N days left" or "Met". A collapsible "Past weeks" list keeps up to 26 weeks of Met and Missed.

- **Fill in the launcher** opens the launcher with the car and track filled in. It never launches the game.
- **Reroll** swaps the challenge for another. You can do it once a week while it is not met.

**How it is chosen.**

- A car and track can be picked once it has 3 valid laps.
- Choices are weighted by how near you are to the next [Mastery](#mastery) level, how long since you drove it, and stars (a starred track weighs more). The last two weeks' picks sit out.
- The target is the next level's time when you are within 1% of your PB. Otherwise it is 0.4% under your PB, at least 0.1 s.
- It counts as met when a counted lap (valid, timed, not in an excluded session) beats the target that week.

**Tips and limits.** **Fill in the launcher** only works when that game's launcher can take the pick (EVO needs the car known to EVO and a track writable for practice). See [launchers-and-mods.md](launchers-and-mods.md).

## Races

**What it is.** A log of every race you drove.

**Open it.** **Analyse → Races**, `#/races`, `g r`. Click a race to open its session.

**Use it.** One row per race: **When**, **Track — car**, **Start → finish** ("P5 → P2 (+3) of 8"), a result chip (win, podium, left early), **Laps** (n / total), **Best**, **Contacts**, **Penalties**, **Winner**. A summary line gives "N races · x wins · y podiums", with per-track and per-car tables (Races, Wins, Podiums, Avg finish). Selects: **All games** (when you have more than one), **All tracks**, **All cars**, **All results** (Wins, Podiums, Left early).

**Tips and limits.**

- Contacts are damage the engineer called. Penalties are AC only. The winner needs the laptrace in-game app in AC; ACC and EVO only know when it was you.
- A race is written when the race session ends (a new session, a session type change, or 20 s of no data). Races with no completed lap are not kept.
- You need to have driven the race for it to be logged.

## Stages (AC Rally)

**What it is.** Your rally stage runs. One stage run is stored as one lap, counted as finished within 5 m of the stage length. AC Rally support has had little real driving so far, so expect rough edges. See [../ac-rally.md](../ac-rally.md).

**Open it.** **Analyse → Stages**, `#/stages`. Rally rows in the Laps list say "Run" and link to **Stage runs**.

**The list.** **Stage**, **Length**, **Runs**, **Best**, **Car**, **Last driven**.

**A stage page.**

- A runs table: **A** / **B** pick buttons, **#**, **Car**, **Time**, **Gap**, the stage clock at each split, **When**. The fastest time between two splits per column is purple. "Best splits together" shows the sum.
- **Splits** buttons: **Every 10%** or **Every 1 km**.
- A pace-notes and co-driver panel (see [coaching-and-engineer.md](coaching-and-engineer.md)).
- A **Compare** of two runs: a route map coloured green where B gains and red where B loses, with numbered splits and Start/Finish flags; a delta chart by distance ("B behind ↑ / B ahead ↓") with a hover read-out; and a per-split table **To / A / B / B vs A**. By default A is your best run and B your latest other run.

**Maps.** Stage maps are drawn from the car's real position. Runs recorded by an early build drew a tiny, sideways line; the server repairs them the next time it starts.

**Tips and limits.** There is no vs ideal or vs sim for rally, and the surface is not shown (the game does not publish it).

## Home

**What it is.** The landing page, with the main answers from your recorded laps on one screen.

**Open it.** Click **laptrace** in the top bar, `#/`, `g h`.

![Home page: weekly challenge, last session, what to work on next and health](../images/guide/home.webp)
*Home: the weekly challenge, your last session, what to work on next and a health summary.*

**What you see.**

- A greeting ("Good morning", "Last drove <track>, 12 min ago.") and an **All laps** button.
- The [Weekly challenge](#weekly-challenge) card.
- **Last session**: best lap with "vs PB" and "vs sim" gaps, **Laps**, **Average**, **Sim lap**, and buttons **Open session**, **Best vs sim**, **Best vs ideal**, **Progress**.
- **What to work on next** (the session plan), with a link to change it on the pit wall.
- **Week of …** (Sessions, Laps, Driven, PBs) with a **Week summary** link.
- **Health**: "Everything is working" or "N parts need attention" (see [settings-and-system.md](settings-and-system.md)).
- **Recent sessions** (six, with **All sessions**).
- **Ratings**, "Closest to the next level", "Latest milestones", and **Achievements · n of m**.
- Quick links to the Dashboard, Pit wall, Phone, Laps, Sessions and Progress, and a link to the phone launcher.

**Tips.** Cards fill in as their data arrives. With no laps it says "No sessions yet. Drive some laps and the last one shows here." It is most useful after a few sessions across several days.

## Kilometres driven

**What it is.** Distance, measured along each lap's own samples. Out and partial laps count, and teleports over 100 m are ignored. Excluded sessions are shown apart ("N km (M km in excluded sessions)").

**Where.** The **Distance** stat on the [Week](#week) page and Home's week strip, the **Distance** column on Tracks and the track page ("N km driven"), and the Distance [achievements](#achievements).

## Corner names and turn numbers

**What it is.** One numbered corner list per track, used by Coach, brake points, consistency, fundamentals, the track page, Incidents and the race engineer.

**Where the list comes from.** The first source that works:

1. The game's AI line (AC): corners where the line bends tighter than 200 m.
2. A line built from your driven laps (EVO, ACC).
3. Otherwise the speed minima of your fastest lap.

The track page says which one it used: "the game's AI line", "the line driven on your laps" or "your fastest lap's speed".

**Names.** Real names exist only for Lime Rock Park (no chicane) and Laguna Seca, for example Big Bend or Corkscrew. Everywhere else it reads "Turn n".

---

See also: [live.md](live.md) for the pages that record these laps as you drive, [coaching-and-engineer.md](coaching-and-engineer.md) for the voice coaching and debriefs, [setups.md](setups.md), [rl-driver.md](rl-driver.md), [video-and-obs.md](video-and-obs.md), [settings-and-system.md](settings-and-system.md), [../ac-rally.md](../ac-rally.md), [../evo-setups.md](../evo-setups.md) and the [guide index](README.md).
