# Setups

laptrace keeps a history of the car setups you drove, shows how each one changed your lap times, reads understeer and oversteer from your own laps, and can turn what it finds into a new setup file for you to try. It can also put two cars side by side and show the setup presets Assetto Corsa EVO ships with.

How much you get depends on the game. Setup capture (laptrace remembering which setup a lap was driven on) works in Assetto Corsa only, and only while the laptrace in-game app (the CSP app) is running. See [Launchers and mods](launchers-and-mods.md) for installing it.

| Game | Setup saved with each lap | Setups page and setup assistant |
|---|---|---|
| Assetto Corsa | Yes, with the laptrace CSP app | Yes. The assistant starts from the setup of your latest lap. |
| Assetto Corsa Competizione | No (ACC does not publish its setup) | The assistant only, starting from a setup file you saved in ACC. Not yet checked in a live session. |
| Assetto Corsa EVO | No (it keeps no setup files) | Not on the Setups page. Use [EVO setups](#evo-setups) for the built-in presets. |

On this page:

- [The setup lab](#the-setup-lab)
- [Handling hints](#handling-hints)
- [Setup assistant](#setup-assistant)
- [What each setup change did](#what-each-setup-change-did)
- [Setup ideas from the simulated car](#setup-ideas-from-the-simulated-car)
- [Setup on the compare page](#setup-on-the-compare-page)
- [Compare cars](#compare-cars)
- [EVO setups](#evo-setups)

![The Setups page: a table of each setup with laps and best time, handling hints and the Suggest a setup change button](../images/guide/setups.webp)

*The Setups page for one car and track: setups in the order you first used them, the handling hints and the setup assistant.*

## The setup lab

**What it is.** Every setup you used for a car on a track, in the order you first used it, with the laps you did on it, your best and average time, and what changed from the setup before.

**Open it.** **Car → Setup**, `#/setups`, or press `g` then `u`.

**Use it.** There is one section per track and car. The table columns are **Setup** (#1, #2 and so on), **Used** (first and last date), **Laps** (valid laps / all laps), **Best**, **Average** and **Changes from the setup before** (for example `Brake power 100 → 80`). The best and average use valid timed laps only.

- When a car has more than one setup, the quickest one is tagged **fastest**, and each setup shows its gap to the one before ("−0.753 vs #1").
- The link **compare best laps #1 vs #2** opens your best lap on each setup in the lap compare page.
- The link **What each setup change did →** (only with two or more setups) opens [the timeline](#what-each-setup-change-did).
- **Ideas from the simulated car →** at the top right opens [setup ideas](#setup-ideas-from-the-simulated-car).
- A footnote such as "16 more laps with no setup recorded." counts laps driven without the CSP app running.

**Tips and limits.** A fresh install shows "No setups recorded yet. They are saved with each lap while the laptrace CSP app is running." ACC cars appear in a separate block at the bottom of the page, with the assistant only.

## Handling hints

**What it is.** laptrace compares how much the car actually turned with how much your steering asked for. For each corner it labels three phases (on entry, mid-corner, on exit) as **pushing** (understeer: the car turned less than you asked), **neutral** or **loose** (oversteer: it turned more). The hints say which phase and which turns, and on how many of your recent laps, with a setup change to try.

**Open it.** On the Setups page, under each car and track, headed "Handling over your last N laps". There are no controls. An example line: "Pushing mid-corner — turns 2, 5, on 6 of 10 laps."

**Where else it shows.** The same data feeds the **Balance** line on each corner card of the compare page (see [Laps and analysis](laps-and-analysis.md)) and the **Balance** table on a session page (columns Turn, Entry, Mid-corner, Exit).

**Tips and limits.** It needs yaw-rate readings stored with your laps. Laps recorded before that was added show "No yaw-rate readings stored with these laps". Hints appear only when there is a clear pattern.

## Setup assistant

**What it is.** It turns the handling findings and the tyre-pressure advice from your latest session into a short list of one-click setup changes, each with a reason, and saves them as a new setup file. It never changes or overwrites a setup you already have, and it looks up nothing until you press the button.

**Open it.** On the Setups page, the **Setup assistant** box under each car and track. ACC cars have the same box in the ACC block at the bottom.

**Use it.**

1. Press **Suggest a setup change**. The button then reads **Look again**.
2. Read the list. Each change has a tick box (all ticked) and a reason, for example `Anti-roll bar front 2 → 1 (−1)` or `Tyre pressure FL 26.3 → 25.2 psi (−11 clicks)`. Untick any you do not want.
3. Edit the name if you like. The file will be called `laptrace – <name>.ini` (`.json` for ACC).
4. Press **Save as a new setup**. You get "Saved <file>. In AC, load it from the setup screen for this car and track."

If there is no clear pattern it says "Nothing to change: no clear pattern in the findings."

**Tips and limits.**

- It makes at most two balance changes (the most frequent finding first) plus the tyre pressures, one click each.
- The file goes to the game's setups folder for that car and track (in AC: `Documents/Assetto Corsa/setups/<car>/<track>/`, which sits inside the game's Proton prefix on Linux and in your real Documents folder on Windows). The line under the button shows the exact folder. If the name is taken, laptrace adds " (2)". If it cannot find the folder, **Save as a new setup** is disabled; point it at the right place with `LAPTRACE_AC_SETUPS` (AC) or `LAPTRACE_ACC_SETUPS` (ACC).
- AC: the base is the setup of your latest lap, so the CSP app is needed.
- ACC: the base is a setup file already in ACC's Setups folder. When there are several, a **Start from** dropdown picks the base. ACC support has not yet been checked in a live session.
- EVO is not supported.

## What each setup change did

**What it is.** A timeline with one card per setup. Each card shows what changed from the setup before, your best and median lap and how much your laps vary, a one-line verdict, and corner by corner what happened to entry speed, minimum speed, exit speed and brake point. Changes smaller than your normal lap-to-lap noise are greyed out, so you do not chase luck.

**Open it.** On the Setups page, **What each setup change did →**. The address is `#/setupfx?...` with the game, track, layout and car in it.

**Use it.** Each card is headed "Setup #n" with its dates. The stats are **Best**, **Median** and **Spread**, plus "N valid / M laps" and how many off laps were left out (laps over 107 % of your best). The verdict reads like "Median lap 0.21 s faster than #1: more than lap-to-lap noise (0.08 s)." The corner table has columns **Corner**, **Entry**, **Min**, **Exit** and **Brakes before apex**. The toggle **Only corners that changed** switches to **All corners**.

**Tips and limits.** laptrace only calls a change real when both setups have a few clean laps. With fewer, the verdict says so. Corner names come from the track's shared corner list; without one you get "No corner list for this track yet, so lap times only." AC with the CSP app only.

## Setup ideas from the simulated car

**What it is.** The [RL driver](rl-driver.md) laps a simulated copy of your car, changing one setup part at a time (brake bias, mechanical balance, downforce on cars with a wing, tyre grip). This page lists changes worth more than 0.1 s that the simulated drivers agree on. It never writes a setup.

**Open it.** On the Setups page, **Ideas from the simulated car →**, or `#/setupsim`.

![Setup ideas page: per car and track, what the sweep found and what to trust](../images/guide/setupsim.webp)
*Setup ideas: each swept car and track, with the changes worth trying and the ones the drivers disagree on.*

**Use it.** Each car and track card has a **Worth trying** list, for example "Brake bias −2 % front: −0.18 s a lap (high confidence)", with a confidence label (high, medium, low or within noise). It also lists **Disputed** changes (one driver gains, another does not), a tyre-grip line that says what getting your pressures into their window is worth, an expandable **Every change tried**, a **Not in the model** list and **Before you trust it** caveats. To try a suggestion, change it in the game, or use the setup assistant.

**Tips and limits.** This is an advanced feature. The page only reads result files, and a normal install has none: it says "No sweeps yet. Run ml/laptrace_ml/setupsweep.py; it writes to <folder>." Making them needs the ML environment, a trained simulated driver for that car and track, and an NVIDIA GPU. See [Training your own driver](rl-driver.md#training-your-own-driver).

## Setup on the compare page

**What it is.** The **Setup** section at the bottom of the compare page shows what changed in the car between lap A and lap B.

**Open it.** Pick two laps in **Analyse → Laps** and open the comparison. The section is not shown when A is the ideal or simulated lap.

**Use it.** A table lists **Setting**, **A** and **B**, with changed values highlighted, then "N settings changed, M the same." If nothing differs you see "Same setup on both laps (N settings)." An **In-car (end of lap)** table adds Brake bias, TC, ABS and Engine brake as they were at the end of each lap.

**Tips and limits.** AC with the CSP app only. Without it: "No setup recorded for these laps (setup capture started 2026-11-29; it needs the laptrace CSP app)."

## Compare cars

**What it is.** Two cars side by side: their specs from the game's own data (the better value is marked green), a power and torque chart, your own driving in each, and your best lap on every track you drove both on.

**Open it.** **Car → Compare**, `#/cars/compare`, or **Compare** on a [car page](laps-and-analysis.md#cars-and-the-car-page). You can also press **Compare with…** on an EVO car card in the Launch EVO page, or the **compare** link next to the car in the AC launcher.

**Use it.** Pick the game with the **EVO** or **AC** tabs, then choose **Car A** and **Car B** (listed by class, then name). Tick **Show only driven cars** to shorten both lists; a car you already picked stays in them. The address keeps the filter. **⇄** swaps the two. The panels are:

- **Specs**: power, torque, weight and so on, with "Green: better".
- **Power and torque**: torque as a solid line on the left axis (Nm), power dashed on the right axis (hp), A in blue and B in orange.
- **Your driving**: distance, laps, tracks, races (wins and podiums), pace rating, incidents per 10 km and mastery levels.
- **Same track**: your best lap in each car on every shared track with the gap, and a **Compare laps →** link that opens those two laps. Tracks driven in only one car are listed as "A only" or "B only".

**Tips and limits.** EVO and AC only (no ACC). EVO has no spec sheet, so its power and torque come from the engine curve with turbo boost: close, not exact. Differences under 0.5 % show no winner. The spec side needs only the game installed; **Your driving** needs recorded laps.

## EVO setups

**What it is.** A read-only viewer for the setup presets each EVO car ships with (about 80 cars, over 100 presets), grouped like the game's setup screen (Tyres, Aero, Suspension, Dampers, Diff, Brakes, Electronics, Fuel, Other), with a diff between two presets. Nothing here changes a setup.

**Open it.** `#/evo/setups`. It is linked as **Setups** on the EVO content page and in the sub-line of the Launch EVO page.

**Use it.** Row A picks a car and one of its presets (the car list shows how many presets each has; labels include "(default)" and "(saved, <track>)"). Row B, **Compare with…**, picks a second car and preset to diff against. Tick **Fixed values too** to also show settings the setup menu cannot change, and **Only differences** (when B is chosen) to hide the rest. The tables read **Setting**, **A**, **B**, **B − A**. Where the game counts clicks you also see "click n/N", and wheels with equal values fold into one row. The footer says "N settings differ." Your choices are remembered in the browser.

**Tips and limits.** EVO only. Values are physical units (psi, N/m). It also lists custom `.carsetup` files it finds in your EVO Saved Games folder, but that folder layout is not yet confirmed. How the presets are read is in [EVO setups in depth](../evo-setups.md).

See also: [Laps and analysis](laps-and-analysis.md), [Coaching and the race engineer](coaching-and-engineer.md) (tyre pressure coach), [RL driver](rl-driver.md), [Launchers and mods](launchers-and-mods.md), [EVO setups in depth](../evo-setups.md), [Guide index](README.md).
