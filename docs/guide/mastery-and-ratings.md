# Mastery levels and the pace rating: what they are measured against

A mastery level (Rookie, Club, Pro, Alien) and the **Pace** rating both hold
your PB against a reference lap for that car and track. Until December 2026
that reference was always the [simulated lap](laps-and-analysis.md#simulated-lap),
which is learned from your own laps: five clean laps could reach Alien. Now
laptrace uses a reference that does not learn from you wherever one exists, and
says which one on every level.

## The references, in order

The first one that exists for the car and track is used.

| Reference | Where it comes from | Club | Pro | Alien |
|---|---|---|---|---|
| **Kunos** (AC) | The game's special events: a Hotlap event for this car, track and layout | bronze | silver | gold |
| **AI 100%** (AC) | One AI lap at 100% strength, measured on request | ≤ 104% | ≤ 101.5% | ≤ 100% |
| **Your target** | A time you type: a friend's lap, a hotlap video | ≤ 104% | ≤ 101.5% | ≤ 100% |
| **Self** | Your simulated lap, after 15 valid laps | ≤ 104% | ≤ 101% and consistent | ≤ 100% and consistent |

A fixed time (Kunos, AI, target) gives a level from your first valid lap.

**Consistent** (self only) means at least half of your latest 20 valid laps are
within 1% of the PB. Pro or Alien pace without it stays Club, and the page says
"Pro pace: half your laps within 1% for it". Against a lap that learns from you,
one lucky lap should not be enough.

**Kunos times** are read from `content/specialevents/*/event.ini` in the AC
folder: about a hundred Hotlap events, each for one car on one track. Mod tracks
and most car/track pairs have none. When two events share a car and track, the
faster gold is used. The times stay in the game folder; laptrace only reads them.

**AC EVO** has no local medal times: its package has fields for gold, silver
and bronze times, but they are empty there, filled in by Kunos' servers. EVO
uses your target or your own simulated lap.

## Setting a reference

On the Mastery page every row has **Reference…**. It shows the Kunos event (if
any), the AI lap and your target, and which one is used.

- **Your target**: type a lap time (`1:32.4` or `92.4`) and an optional note,
  then **Save**. **Clear** removes it.
- **Measure AI reference** (AC only): laptrace writes a 4-lap race against one
  AI car of the same model at 100% strength, you starting behind it, and starts
  AC as the launcher does. Do not drive: let the AI run its laps, then quit. Each
  valid AI lap of that car on that track in the next 3 hours lowers the stored
  time; the fastest is kept. A race where you drove under 2 laps does not count
  for your race rating. AC must be closed, and the layout needs an AI line.
  **Measure again** starts over; **Clear** removes it.

## The pace rating

Each session's best valid lap is placed on the same reference: its Alien time
scores 2500, its Pro time 2000, its Club time 1250, with straight lines between
and 250 points per percent of the reference lap beyond them (at most 3000). The
**Alien pace** achievement (2500) therefore means Alien times against that same
reference. A car and track count for the pace rating once they have a level.

## Achievements and the weekly challenge

**Club**, **Pro**, **Alien** and **Out of this world** count the levels as they
stand now; each says what it was measured against ("vs Kunos gold"). The weekly
challenge's target is the next level's time when it is close, with the reference
named ("1:27.000 reaches Pro (Kunos silver)").

## Why a level can drop

Levels are worked out each time from your laps and the references. A level can
drop when a stricter reference appears (you measure the AI, or type a target),
or when your simulated lap gets faster. The change of December 2026 dropped
most levels earned against the simulated lap; that is intended.
