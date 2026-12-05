# laptrace user guide

laptrace records every lap you drive in Assetto Corsa, Assetto Corsa EVO,
Assetto Corsa Competizione and Assetto Corsa Rally, and shows it all as a local
website: live pages while you drive, lap analysis and coaching afterwards. It
runs on your own PC (Linux or Windows); any browser in the house can open it —
the PC, a phone on the wheel stand, a tablet as a pit wall.

This guide explains every page: what it is, how to open it, how to use it, and
its limits. It versions with the code, so it describes the build you have.

![Home page: weekly challenge, last session, what to work on next and health](../images/guide/home.webp)

*The home page after a session: your last run, the weekly challenge and what to
work on next.*

## Start here

1. [Getting started](getting-started.md) — what you need, installing on Linux
   or Windows, setting up each game, opening laptrace on a phone or tablet.
2. Pick a car and track under **Drive** and drive a few laps. They appear
   under **Analyse → Laps** as soon as each lap ends.
3. Open **Dashboards → Pit wall** on a second screen next time, and switch the race
   engineer on there.

## The guide, by area

| Page | What it covers |
|---|---|
| [Live pages](live.md) | Dashboard, pit wall, phone view, race tools, idle screen, stream overlay, the recording switch |
| [Laps and analysis](laps-and-analysis.md) | Laps list, compare, 3D replay, theoretical best and sim lap, corner views, sessions, progress, tracks and incidents, cars and the car page, mastery, ratings, achievements, week, weekly challenge, races, rally stages, sharing laps, MoTeC |
| [Mastery and ratings](mastery-and-ratings.md) | What levels and the pace rating are measured against: Kunos times, the AI at 100%, your target, your simulated lap |
| [Coaching and the race engineer](coaching-and-engineer.md) | Race engineer voice, practice coach, push-to-talk, spotter, strategy, tyre pressures, goals, plans, debriefs |
| [Setups](setups.md) | Setup history, handling hints, setup assistant, setup ideas from the simulator, car compare, EVO presets |
| [RL driver](rl-driver.md) | The reinforcement-learning driver trained on your laps: ghosts, ideal line, tips, shadow mode, and (development builds) driving in EVO and AC |
| [Video and OBS](video-and-obs.md) | OBS recordings synced to laps, Set up OBS for me, storage |
| [Shakers](shakers.md) | Bass shaker effects, output device, per-car profiles |
| [Launchers and mods](launchers-and-mods.md) | Launch AC, ACC, AC Rally and EVO from the browser, session types, phone launcher, EVO auto-start, mods, ghost in AC |
| [Liveries](liveries.md) | Paint your own skins for AC and ACC |
| [Settings and system](settings-and-system.md) | Settings, photo backgrounds, health, backups, notifications, What's new, search, keyboard shortcuts |
| [Troubleshooting](troubleshooting.md) | No laps, red status dot, silent voice, phone can't connect, and other common questions |
| [Architecture](../architecture.md) | How the parts fit together: games, bridge, server, pages, voice, ML, with ports |

## Finding your way in the app

![The top bar with the Analyse menu open](../images/guide/menu.webp)

The top bar, left to right:

| Menu | Pages |
|---|---|
| **Drive** | The launcher (EVO, AC, ACC and AC Rally tabs). A plain link, no dropdown. |
| **Dashboards** | Dashboard, Pit wall, Phone, Overlay — see [Live pages](live.md) |
| **Analyse** | Laps, Sessions, Progress, Tracks, Cars, Week, Races, Stages — see [Laps and analysis](laps-and-analysis.md) |
| **Achievements** | Achievements, Ratings, Mastery, Weekly challenge |
| **Car** | Setup, Compare (two cars), Shaker, Livery editor — see [Setups](setups.md), [Shakers](shakers.md) and [Liveries](liveries.md) |
| **AI Driver** | RL Shadow; RL Driver too in a build with real driving on — see [RL driver](rl-driver.md) |
| **Mods** | EVO content, mods and setups — see [Launchers and mods](launchers-and-mods.md) |
| **System** | Health, Settings, Video, Debug — see [Settings and system](settings-and-system.md) |

The **laptrace** logo goes home. **Search** (Ctrl-K, or Cmd-K) jumps to any
page, car or track, including the pages that are not in the menus (Setup ideas,
Launch AC, the phone launcher). **?** lists the keyboard shortcuts (`g` then a
letter, e.g. `g l` for laps, `g c` for cars). On a phone or a narrow window the
menus fold into a ☰ button. The full-screen driving pages hide the top bar:
press Esc to go back.

## Games at a glance

| Game | Status |
|---|---|
| Assetto Corsa | Full support. Install Content Manager and Custom Shaders Patch: the laptrace CSP app adds every car's position, splits, assists and the setup. |
| Assetto Corsa EVO | Full support, plus launcher, setups, liveries and mods. No sector splits and no setup capture (the game does not publish them). |
| Assetto Corsa Competizione | Recorded from Kunos's published layout; not yet checked in a live session. Launcher and livery editor. |
| Assetto Corsa Rally | Stages, splits, pace notes and a launcher; little real driving checked so far. The game publishes no damage. |

## A word on privacy

Nothing leaves your PC unless you set it up: no account, no cloud, no
telemetry about you. The optional extras that do talk to something else are
the ones you configure — a phone notification service, a backup copy to
another machine, OBS, a local language model for debriefs.

See also: the project [README](../../README.md) and the topic docs in
[docs/](../).
