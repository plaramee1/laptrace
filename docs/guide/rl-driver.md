# RL driver

The RL driver is a computer driver that learns to lap a car and track by trying laps in a simulator built from your own laps. RL stands for reinforcement learning: it drives thousands of simulated laps and keeps whatever is faster. laptrace uses it as a coach. You can watch its laps as ghosts, see where it is quicker corner by corner, see its racing line, and, in shadow mode, see what it would have done while you drive.

**In a normal build the RL driver never touches the game's controls.** It learns in a simulator and gives advice. Letting it drive the real car is a separate experiment that is switched off unless you build laptrace with a special feature (see [Driving the real car](#driving-the-real-car-experimental)).

It also does not come trained. A fresh install has no RL driver laps, tips or shadow runs, and the pages say so. Training one is a command-line job today (see [What you need](#what-you-need) and [Training your own driver](#training-your-own-driver)). The ideal line and the simulated lap further down do not need any training.

On this page:

- [What you need](#what-you-need)
- [The RL driver page](#the-rl-driver-page)
- [RL ghost laps](#rl-ghost-laps)
- [RL driver tips](#rl-driver-tips)
- [RL shadow](#rl-shadow)
- [Ideal line](#ideal-line)
- [Simulated lap](#simulated-lap)
- [Training your own driver](#training-your-own-driver)
- [Driving the real car (experimental)](#driving-the-real-car-experimental)

## What you need

- **A game and car.** The RL driver works with Assetto Corsa and Assetto Corsa EVO. A driver is trained for one car on one track (and layout), from your valid laps of that combination. ACC and AC Rally are not covered here; both are still marked as not yet checked in a live session.
- **The ML Python parts.** Open the setup page (`#/firstrun`) and install **ML driver** under Optional. It is PyTorch for training and the RL driver, about 3 GB, and it needs an NVIDIA GPU. Restart laptrace afterwards so it uses the new install.
- **Enough laps.** The batch script `ml/run_more.sh` only trains combinations with at least six valid laps of yours.
- **Linux for now.** The training scripts are shell scripts and the documentation is written for Linux. On Windows the setup page can install the ML environment, but a Windows training workflow is not documented yet.

Everything that touches the GPU waits while a game is running and stops if a game starts (the game lock; see [Settings and system](settings-and-system.md) and [Health log and game lock](../rig-health.md)). Training works on a copy of your database, never the live one.

## The RL driver page

**What it is.** The home of the trained driver. The title is "RL driver" with the line "The policy trained in the lap simulator. Its laps show up as ghost laps; shadow mode runs it beside your driving."

**Open it.** **AI Driver → RL Driver** in a build with real driving on; otherwise the **RL Driver** breadcrumb on RL Shadow, search (Ctrl-K), or `#/ml-driver`. **AI Driver → RL Shadow** opens [shadow mode](#rl-shadow).

**Use it.** In a normal build the page shows a note ("Driving the car in the game is off in this build. See RL shadow for what it would do while you drive, and Laps for its ghost laps.") and two tabs:

- **Learning** (panel "Learning from real laps"): the status of the loop that lets the driver learn from runs in the real game. It lists each policy version with a status chip (**best**, **on trial**, **drove worse**, **replaced**), real lap times, pace against your best, and **Recent runs**. A checkbox **Keep training between runs** only matters with that loop.
- **Runs** (card "Runs"): every logged preview, drive and calibration, frame by frame, with charts of the line and the pedals. Click a row for detail.

**Tips and limits.** Both tabs are fed by the experimental real-car loop, so in a normal install they stay empty: "Learning loop not running. Start realtrain on the game PC (docs/ml-driver-realtrain.md)." and "No runs yet: a Preview, a drive or Calibrate writes one." Everything else on this page works without them.

## RL ghost laps

**What it is.** The RL driver's laps in the simulator, stored as laps labelled "RL driver" so you can open them like any other lap: map, road-scale view, traces and replay. They never count as yours. They are left out of your personal best, reference lap, ideal lap, simulated lap, progress, sessions and goals. A ghost that left the track is stored as a DNF (did not finish).

**Open it.** **Analyse → Laps** (`#/laps`).

**Use it.**

- Ghost laps are hidden by default. The **RL driver** chip in the row of filters (next to **Pit/out** and **Invalid**) shows or hides them. A chip appears only when there are laps of that kind.
- A ghost lap has a **sim** badge. Hover it for "Driven by the ML driver in the lap simulator".
- **▶ Watch** opens the compare page with your best lap as A and the ghost as B, already playing at 1×. You can also add `?play=<speed>` (0.25, 0.5, 1, 2 or 4) to a compare address, `&at=<metres>` to start from a point on the lap and `&pause` to hold there.
- A DNF ghost shows "B DNF · off at <metres>" in the compare header and its traces go blank after that point.
- In Assetto Corsa with the CSP app, **Settings → Ghost in AC** has a mode **RL driver** that draws the RL driver's fastest lap on the track as a see-through car. See [Launchers and mods](launchers-and-mods.md).

**Tips and limits.** Getting ghost laps into laptrace is an advanced step: you export them from a trained model, then import the files with the `import_ghost` example from the repository (see [Training your own driver](#training-your-own-driver)). AC and EVO combinations with a trained driver only.

**EVO ghost file (advanced).** There is no page for this. With `LAPTRACE_EVO_GHOST=1` the server can write a lap as an EVO `.ghost` file through its API. The format has not been confirmed against a real game file, so treat it as experimental. See [EVO ghost](../evo-ghost.md).

## RL driver tips

![The RL driver tips panel on the compare page: corners where the ghost is quicker, with the time gained and what it does differently, and a brake points table below](../images/guide/rltips.webp)

*The RL driver tips panel, with the brake points table that sits below it on the compare page.*

**What it is.** A list, on the compare page, of the corners where the RL driver is quicker than your best lap and what it does differently there: "T5: 2 m tighter at the apex, 4 km/h more on the exit". The biggest gain comes first.

**Open it.** Open a comparison from **Analyse → Laps**. The section **RL driver tips** shows only when an RL driver lap exists for lap B's car and track.

**Use it.** The header reads "RL ghost m:ss.mmm · your best m:ss.mmm" with a link **Compare ghost with your best →**. Each tip shows the time it gains ("−0.19 s"), the advice, and a grey line saying whether one of your own laps was already as quick in that corner. Click a tip to zoom the charts to that corner. Notes below the list explain gaps, for example "No tips from T3, T7: the ghost runs past the track edges there."

**Coach mode.** The checkbox **Coach mode says these** makes the practice coach speak the top tip before its corner and then check your next pass. It counts as done when you moved at least halfway to the ghost's value. A **Said this session** list shows what it said. This needs the engineer voice (see [Coaching and the race engineer](coaching-and-engineer.md)).

**Tips and limits.** If the ghost is not quicker anywhere it keeps on the track, you see "The ghost is not quicker than your best in any corner it keeps on the track." Track edges come from the AC AI line, or from the road you have driven in EVO.

## RL shadow

**What it is.** The trained driver runs beside you while you drive. It has no gamepad and sends nothing to the game. It only works out what it would do from where your car is, and logs its steering, throttle and brake next to yours. laptrace then compares them corner by corner and checks whether its commands look sane for a real car.

**Open it.** **AI Driver → RL Shadow**, or `#/rl-shadow` (and `#/rl-shadow/<run>` for one run).

**Use it.**

1. Start a session in the game, then press **Start shadow** at the top right. It uses the newest finished driver for that game, track and car. The line under the title shows "Shadow running (pid …)" while it works, and the button becomes **Stop shadow**.
2. The list on the left, **Runs**, has one entry per run: "<track> · <car> <when> · <mode> · N laps". The mode is live or replay.
3. Click a run. A card says **Sane** or **Not sane** ("Commands look sane over N frames…" or "Not ready for the real car: …"). Below it, a table "Per corner, over N laps (median)" has the columns **Corner**, **Brake: you**, **RL**, **Δ**, **Full gas: you**, **RL**, **Δ**, **Steer: you**, **RL** and **What it does differently** ("same as you" when nothing differs). Δ is the RL driver minus you, so plus means later. Steer is the average wheel angle from turn-in to the apex.
4. Expand a lap under the table and press **Open this lap →** to see it on the compare page.

**Shadow on the compare page.** If a shadow run covered lap B, the compare page has a section **RL shadow on this lap**. It tags the run "commands sane" or "commands not sane", lists what the driver would have done differently, and links **Whole run →**. Click a line to zoom the charts to that corner. If nothing differs: "It would have done what you did in every corner."

**Coach mode.** The card **Coach mode** has the checkbox **Says the shadow's tips before each corner**. In practice the coach then speaks one tip at a time, the biggest difference first (brake later or earlier, full throttle sooner; steering differences are not spoken). It only uses runs with enough laps whose commands passed the sanity check. The line under the checkbox names the run, or says "Tips load with the first lap of a session." The voice must be running.

**Tips and limits.** AC and EVO combinations with a trained driver. A live shadow needs the game running. A replay shadow, built from your recorded laps, is a command-line step on a copy of your database. Shadow mode blocks any gamepad output, and it is available in the normal build.

## Ideal line

**What it is.** The game's own ideal racing line, drawn as a dashed yellow line on the compare page's track map, the road-scale "At the cursor" view and the corner views. On a corner card you also see "Ideal line at the apex: B 1.2 m inside (A on it)".

**Open it.** On the compare page, tick **Ideal line** (it has a yellow swatch) in the track map legend. The choice is remembered in the browser. If the game has no line for the track, the checkbox is hidden.

**Tips and limits.** AC and EVO only, not ACC. AC's line is the AI line; EVO's comes from the game's content package, which laptrace must be able to find. laptrace only reads the game folders. This does not need a trained driver.

## Simulated lap

![The compare page with lap A as the simulated lap, which is much faster than lap B, and the sector table beside it](../images/guide/simcompare.webp)

*Your best lap against the simulated lap: the fastest lap the car could do within the limits you have shown.*

**What it is.** A minimum-time lap computed from the grip, braking and acceleration the car held on your valid laps. It runs along the game's AI line or your best lap's path, whichever is faster. It is not the RL driver; the RL driver's simulator is built on the same limits. It tells you how much is left in the car.

**Open it.** In **Analyse → Laps**, the link **vs sim** on your personal best lap of each car and track (hover: "Against a lap simulated from this car's limits"). It opens `#/compare/sim/<lap id>`. A session page also shows a **Sim lap** figure. See [Laps and analysis](laps-and-analysis.md).

**Use it.** The compare header shows "A Sim lap · m:ss.mmm". The **Simulated lap** section has the stats **Sim lap**, **Personal best**, **Ideal lap** and **This lap (B) vs sim**, and a table with **Corner**, **Grip used** (a bar, "at the limit" from 98 %), **Lap B** and **Sim** speeds. Click a corner to zoom the charts to it.

**Tips and limits.** It needs valid laps ("No simulated lap yet for this car and track (needs valid laps)."). It is not available on rally stages. If the sim is more than 5 % faster than your best you get a warning that it is probably too optimistic. It does not model tyres, kerbs, balance, gear-shift time or the tightest hairpins.

## Training your own driver

There is no page for this. It is a set of command-line tools in the `ml/` folder of the repository. They are research tools: the GPU choice is tuned to the author's PC (`GPU=cpu` trains without CUDA, slowly), and the documentation is for Linux. The full details are in [ml/README.md](../../ml/README.md).

The usual order:

1. Drive enough valid laps of a car and track (at least six).
2. Install **ML driver** on the setup page (see [What you need](#what-you-need)).
3. Run `ml/run_rl.sh <name>`. It copies your database, builds a dataset, trains a first driver from your laps, checks the simulator against the simulated lap, then improves it by reinforcement learning (about 15 to 25 minutes per combination on a GPU) and writes a report to `ml/reports/<date>/report.md`. `ml/run_more.sh` does this for every combination with at least six valid laps and also builds pit-exit paths and ghost laps.
4. Turn a trained driver into ghost laps with `laptrace_ml/export_ghost.py`, then import them with `cargo run -p laptrace-server --example import_ghost -- <files>`. Importing needs the Rust toolchain.
5. For setup ideas, run `laptrace_ml/setupsweep.py` (see [Setups](setups.md)).

`ml/run_sim2real.sh` is a later step. It fits the simulated car to what your real car did in shadow runs and fine-tunes the driver in that corrected car. It keeps the new driver only if it laps the corrected car faster, otherwise it saves it as rejected.

Where things live: models in `~/laptrace-ml/models` (`LAPTRACE_ML_MODELS`), the Python in `LAPTRACE_ML_PYTHON`, the code in `LAPTRACE_ML_DIR`. They stop while a game runs and resume when it closes.

## Driving the real car (experimental)

**This is experimental, unsupported and off by default. Never use it online.** It exists only if you build the server with the `real-driver` feature (`LAPTRACE_FEATURES=real-driver` in `deploy/deploy.env`), and only on Linux, because it needs a virtual gamepad. Even then, `LAPTRACE_REAL_DRIVER=off` turns it off again without a rebuild. In a normal build the RL driver page shows only the Learning and Runs tabs, the server refuses the driving requests, and the command palette has no "Arm RL driver" action.

In a real-driver build the page gains two tabs. **Setup** has a checklist, a **Virtual pad** switch (turn it on before you start the game), buttons to bind steering, throttle and brakes in the game once, and a **Calibrate** step (a run's **Use this calibration** button stores the result). **Drive** has a model picker and **Preview (no control)**, a **Demo lap** that can start EVO (or AC, below) and take it to the pits, lets the driver lap, then opens the replay against your best, **Start from the pits** with a **Pit exit** map, and **Arm RL driver**. It only takes over when armed, on the racing line, at speed, with your hands off, and it releases the car if you touch the wheel or pedals, leave the track, spin or switch windows.

**In Assetto Corsa** the Setup tab adds an **AC controls** card. With AC and Content Manager closed, **Use laptrace RL controls** backs up your `controls.ini`, saves a "laptrace RL" preset in Content Manager's list and switches AC to it (the virtual pad, AC's X360 input). Your wheel does nothing in AC until you press **Back to my controls**, which puts your own file back byte for byte. The demo lap then starts AC through Content Manager in a **Hotlap, alone** session, drives from the hotlap start onto the racing line and hands over at 40 km/h (phases Launch → Handing over → RL). It needs the preset in use, the car and track in AC, and the car inside the track edges. Details: [RL driver in AC](../ml-driver-ac.md).

Read the warnings and the setup steps in [RL driver in the real game](../ml-driver-live.md) and [Learning from its own laps](../ml-driver-realtrain.md) before you try it.

See also: [Laps and analysis](laps-and-analysis.md), [Coaching and the race engineer](coaching-and-engineer.md), [Setups](setups.md), [Launchers and mods](launchers-and-mods.md), [Settings and system](settings-and-system.md), [Guide index](README.md).
