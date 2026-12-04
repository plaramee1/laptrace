# Community laps: design (step 1)

Status: **proposal, waiting for approval.** Nothing here is built. Steps 2–6 of
the epic start only once this is approved or corrected.

Goal: a driver can opt in to upload laps and then see, for the car/track they
are on, where their PB stands (top times, "top N %"), download another driver's
lap as a ghost or compare target, keep a friends board, and get a
community reference for mastery levels. Off by default; a build that
never turns it on works exactly as today.

## Recommendation in one paragraph

Run a small service on **Cloudflare Workers + D1 (SQLite) + R2 (lap files)**,
on the $5/month Workers paid plan, which covers up to about 10,000 active users
with no other line item. Identity is an **anonymous key pair** created by
laptrace on first opt-in plus a chosen handle — no e-mail, no password, no
account page — with **optional GitHub sign-in** later only to move a handle to a
new PC. Upload only valid **player** laps, by default only a new PB per
car/track, **thinned to 20 Hz** (about 40–70 KB per lap). The service re-runs
the same sanity checks laptrace runs before uploading, keeps each driver's PB
plus a few recent laps per combo, and lets anyone delete one lap or everything
of theirs with one signed request. Friends are a list kept **on the client**,
so the service holds no social graph. Every lap is labelled **declared** or
**verified** (§5a), mod tracks and cars are told apart by a **fingerprint** of
their content files (§5b), and the only social signals are positive ones —
kudos — plus block and hide (§6).

## 1. Hosting

### Assumed load per active user per month

| What | Count | Notes |
|---|---|---|
| Uploads | 20 | New PBs plus the odd "share this lap"; most sessions set no PB |
| Board / percentile reads | 300 | Laps page, pit wall chip, mastery; cached 60 s at the edge |
| Lap downloads (ghost/compare) | 30 | |
| Stored laps | ≤ 3 per car/track driven | PB plus the two latest superseded ones (§4) |

Storage is bounded by drivers × combos, not by time: 30 combos × 3 laps × 60 KB
≈ 5.4 MB per driver at the most, ~1.5 MB typical.

### Options and monthly cost

Prices are the published list prices as of mid-2026; re-check before step 2.

| Option | 100 users | 1,000 users | 10,000 users | Notes |
|---|---|---|---|---|
| **A. Cloudflare Workers + D1 + R2** (recommended) | **$0** (free plan fits: ~40k requests/month, < 1 GB) | **$5** (paid plan; ~400k requests, ~2 GB R2, inside included 10 GB) | **$5–6** (~3.5M requests of 10M included; ~15 GB R2 = ~$0.10 over the free 10 GB; D1 well inside 5 GB / 25B reads) | No server to patch; free egress; TLS, DDoS and rate limiting included. Validation can be the same Rust code compiled to Wasm (workers-rs). |
| **B. Small VPS** (e.g. Hetzner CX22: 2 vCPU, 4 GB, 40 GB disk) running the laptrace Rust server code + SQLite | ~$6 (incl. backups) | ~$6 | ~$9–12 (next size up, or a volume) | Cheapest at 10k+ and reuses axum/rusqlite directly, but someone patches the OS, renews TLS, restores backups, and watches uptime. One box, one region. |
| **C. GitHub-based** (laps as files in a public repo, uploads by PR/Actions, boards on Pages) | $0 | $0, but strained | Not workable | Every uploader needs a GitHub account; minutes of latency per upload; git is a poor store for binary churn (repo size limits); **deletion is nearly impossible** (history, forks); arguably outside GitHub's acceptable use as a database. |
| D. Hosted Postgres (Supabase etc.) | $0 (pauses when idle) | $25 | $25+ | Free tier sleeps after a week idle; the paid floor is 5× option A for nothing laptrace needs. |

A domain is optional (~$1/month); `*.workers.dev` works until then.

**Cost guard.** The Workers paid plan has no hard spending cap, so: per-key and
per-IP rate limits (§6), a maximum upload size of 256 KB, a Cloudflare usage
notification at $10, and a kill switch (a D1 setting that makes the API answer
503 "community is paused"; clients then behave as if it is off).

**Self-hosting.** The service URL is a laptrace setting, so a league or a fork
can run its own copy of the Worker (or the VPS variant) without a new build.

## 2. Identity

| Choice | For | Against |
|---|---|---|
| **Anonymous key pair + handle** (recommended for step 2) | Zero sign-up friction; no personal data on the service; uploads are signed so nobody can upload or delete as you | Lose the key (reinstall without backup) and the old handle is orphaned; one person can make several handles |
| GitHub sign-in only | Real recovery; one handle across PCs; harder to make throwaway handles | Requires a GitHub account (many sim racers have none); the service then holds an account id |
| E-mail magic link | Recovery without GitHub | Stores e-mail = personal data; needs a mail provider; more to secure |

Recommended: on opt-in laptrace creates an **Ed25519 key pair** (kept in the
local database's settings, included in the existing backup, docs/backup.md),
registers the public key with a chosen handle, and signs every upload and
delete (body hash + timestamp; the service refuses anything older than 5 min or
already seen). The handle is unique, 3–20 characters of letters, digits, `_`
and `-`, changeable once a week. A **friend code** — the first 8 characters of
the public key's hash in base32, e.g. `K7Q2-M9XD` — is what you give a friend.

Step 4 may add **"Link GitHub"** (OAuth device flow, which suits a local web
app) as an optional recovery and multi-PC path: the service stores only the
GitHub numeric id against the key, never the e-mail. Not needed for step 2.

## 3. What is uploaded, and privacy

**Opt-in.** Settings ▸ Community: off by default. Turning it on shows exactly
what will be sent, asks for a handle, and offers two modes: *upload new PBs
automatically* (default once on) or *only laps I pick* ("Share" on a lap row).
Nothing is uploaded from before the opt-in unless picked.

**Uploaded, per lap**

- game, game build (AC `ac_version`, EVO `game_version` from the static page),
  laptrace version;
- track, layout, car (folder ids, the same strings laptrace stores), track length;
- lap time, sector times, valid flag, date (**day only**, UTC);
- samples at 20 Hz (§4); in-car settings (TC/ABS/bias) as they are useful for
  comparing;
- the setup **only if** "share setup" is ticked for that lap (default off: setups
  are often private work);
- handle and public key (the signature).

**Never uploaded**: the in-game driver name (often a real name), Steam or any
platform id, PC or user name, file paths, tyre temperatures and pressures (not
needed; keeps the format small), laps whose source is not `player` — AI, online
opponents (`remote`: other people's driving) and imported laps — and anything
from a lap excluded or marked invalid.

**On the service**: IP addresses are used for rate limiting only and not stored
in D1; Cloudflare's own request logs follow its retention. No cookies, no
analytics, no third-party scripts.

**Deletion.** From laptrace: delete one uploaded lap (lap row ▸ "Remove from
community"), or Settings ▸ Community ▸ "Delete everything of mine", which
removes every lap, the handle and the key record. Signed request; the service
deletes D1 rows and R2 objects at once; D1 time-travel backups age out within
30 days. Turning community off does **not** delete by itself — the dialog asks.
If the key is lost, deletion by request to the maintainer with a lap id; that
is the one manual path.

**Public by design.** Handles, times and laps are visible to anyone using the
feature; the opt-in screen says so. A short privacy page ships with step 2.

## 4. Lap data format and size

Measured on real laps: laptrace records ~95 Hz on AC and ~60 Hz on EVO; the
existing share file (`laptrace-lap` v1, share.rs) of a 64 s EVO lap is
118 KB gzipped (366 KB plain), and an average valid lap (106 s, ~10,000 samples) works out at about
300 KB gzipped.

For community use the lap is **resampled to 20 Hz** on `t_ms` (linear for
continuous fields, nearest for `gear` and `tyres_out`) — ample for a ghost car,
a delta trace and a speed/brake overlay — giving **~40 KB for a 64 s lap,
~65 KB for a 106 s lap**. Full-rate laps stay local.

The file is the same `laptrace-lap` JSON (version 2), so a downloaded lap goes
through the existing import path and lands with `source = 'community'` — never
the player's PB, reference or ideal (same rule as imports). Version 2 adds:
`game_build`, `client_version`, `rate_hz: 20`, `handle`, `provenance` (§5a),
`track_fp` and `car_fp` (§5b), and drops `driver`.
Files are stored gzipped in R2 under `laps/<sha256>.json.gz`; D1 holds the
board row (combo, handle, key, lap_ms, sectors, valid, day, build, track_fp,
car_fp, provenance, status, hash).

**Retention**: per driver and combo, the PB plus the two latest superseded laps;
older ones are deleted when a new lap arrives. That bounds storage (§1) and
keeps "my progress against the board" possible.

## 5. Anti-cheat basics

Aim: keep honest people honest and catch hand-edited files. A determined cheater
with modified car physics cannot be stopped by a hobby service; say so on the
board.

Checks, in one shared Rust module (run by laptrace before upload and by the
Worker on receipt, so a refused lap explains itself locally):

1. **Valid lap only**: `valid`, `kind = timed`, no `invalid_reason`, max
   `tyres_out` ≤ 2 throughout.
2. **Time consistency**: samples strictly increasing in `t_ms`; last − first
   within 50 ms of `lap_ms`; sectors (when present) sum to `lap_ms` ± 10 ms.
3. **Coverage**: `pos` runs 0→1 with no gap over 2 % of the lap; distance
   integrated from `x/z` within 3 % of the track length.
4. **Speed vs position**: speed integrated over time matches distance
   travelled from `x/z` within 2 %, segment by segment. This is what catches the
   most likely edit — shifting timestamps to make a lap faster (the test did
   exactly that: 0.412 s faster in a text editor).
5. **Physical limits**: longitudinal and lateral acceleration from `x/z` under
   a generous per-game ceiling (e.g. 6 g), no teleports between samples.
6. **Game build**: stored with every lap. Kunos content keys its board on
   game + track/layout id + car id + game build — for EVO the **major build**,
   since early-access physics changes move times; AC's build no longer changes,
   so in practice one board per combo. Mod content keys on fingerprints
   instead (§5b).
7. **Outlier hold**: a lap more than 1.5 % faster than the current #1 of a combo
   with ≥ 10 drivers, or faster than the Kunos gold medal by more than 3 %, is
   stored as **pending**: visible to its driver only until the maintainer
   approves it.

### 5a. Provenance: declared or verified

Every lap on the service carries one of two labels, set by the service, never
by the uploader:

- **Declared** — read from the game by the driver's own laptrace and uploaded
  as a 20 Hz lap. It passed the checks above, but the service only has the
  client's word for it. This is what step 3 produces, and most laps will stay
  declared.
- **Verified** — the time is backed by something the client did not make up
  alone: a **result from a server or race** (an AC dedicated server's results
  file, sent by the server's operator under their own key, whose lap time,
  track, car and time of day match the upload to the millisecond and minute;
  the operator's tool strips driver names and Steam ids before sending, so
  §3's "never uploaded" still holds), or a **replay check** (the full-rate
  lap, or the game's own replay file, uploaded once and re-checked by the
  service at full resolution before it is dropped; only the 20 Hz file is kept).

Boards show the label as a small mark next to the time (✓ for verified, nothing
for declared) and have a **Verified only** filter; the default view shows both.
"Top N %" and the mastery community reference use the same view the driver has
picked. A declared lap can become verified later; nothing goes the other way
except the maintainer withdrawing a verification.

### 5b. Content fingerprints

A mod track or car can exist in many versions under one folder name, and a new
version can move lap times by seconds. laptrace therefore sends a
**fingerprint** of the content with every lap:

- **Track**: the layout's `.kn5` files, its `data/*.ini` (surfaces, cameras
  excluded), `models*.ini`, and `ai/fast_lane.ai`.
- **Car**: `data.acd` (or the unpacked `data/` folder) and the car's `.kn5`
  files.
- **Left out**: skins, previews, `ui/` text and images, sounds — nothing that
  changes a lap time.

The fingerprint is SHA-256 over the sorted list of (path relative to the
content folder, file hash), shown as its first 8 characters. laptrace computes
it from the game folder read-only, once per file set, and keeps it until a
file's size or modification time changes.

**Mod content keys its board on id + fingerprint**, so laps are only compared on
the same version: installing a new version of a mod starts a new board, and the
old one stays readable with its version shown. **Kunos content keys on id +
game build** as in check 6; its fingerprint is still sent, and a Kunos car or
track whose fingerprint differs from the one most drivers on that build have is
marked **modified** and kept off the main board. EVO has no mod content yet, so
for EVO the game build is the whole key.

## 6. Moderation and abuse

- **No free text** apart from the handle: no comments, names of laps, images.
- **Positive signals only.** A driver can give another a **kudos** — "Clean
  race" (for someone met in an online race, from the race log) or "Thanks" (for
  a lap used as a ghost or compare target) — once per lap per giver. Boards and
  a driver's row show the counts; who gave them is not shown. There is no
  dislike, downvote or rating of people.
- **Block and hide** are the negative tools, and they are **local**: blocking a
  driver removes them from your boards, ghost lists and friends suggestions;
  hiding one lap removes just that lap. The blocked driver is not told and the
  service is not involved, so nobody can pile on through it. Reporting (below)
  is separate and goes to the maintainer.
- Handles: the character rule above plus a small blocklist; the maintainer can
  force a rename.
- **Report** button on a board row (reason picked from a list); three reports
  from different keys hide the lap until reviewed.
- Admin endpoints behind a separate maintainer key: hide/restore a lap, ban a
  key (its laps disappear; uploads refused), approve pending laps, pause the
  service. A one-page admin view in laptrace when that key is present.
- Rate limits: 30 uploads per key per hour, 5 new keys per IP per day,
  600 reads per IP per hour (Cloudflare rate-limiting rules + a D1 counter).

## 7. Secrets and an open-source client

Short version: **there is no shared key to leak**, and the one limit that
remains is true of every host, not of Cloudflare.

**No shared API key in the client or the repo.** Nothing in laptrace's source,
builds or config grants upload rights. Each install creates its own Ed25519 key
pair on opt-in (§2); the private half stays in the local database and never
leaves the PC. The service stores only public keys, and those are public by
design: they are what a signature is checked against, and the friend code is
derived from one. Reading the repo, or a laptrace build, gives nobody anything
they could not get by installing laptrace themselves.

**The Worker's own secrets stay out of the repo.**

- The maintainer's public key (for the admin endpoints, §6) and any token the
  Worker needs are **Worker secrets**, set with `wrangler secret put`, never
  written in `wrangler.toml` or anywhere in the repo.
- D1 and R2 are **bindings**: the Worker reaches them through the runtime, with
  no credentials to store.
- The maintainer's **private** key lives only on the maintainer's own PC, like a
  driver's.
- The Cloudflare account id in `wrangler.toml` is not a secret: it identifies
  the account, it does not grant access to it. Deploys use an API token held in
  the deploying shell (or a CI secret), never committed.
- Step 2 adds a rule to `tools/check-public.sh` that fails on anything shaped
  like a private key (`-----BEGIN … PRIVATE KEY-----`, a raw Ed25519 seed in a
  config file) or a Cloudflare API token, so one cannot slip into a commit.

**The real limit: an open client cannot hold a secret.** This holds on any host
— a VPS, GitHub, anything. Whatever an open-source client knows, its users can
read, so anyone can write their own program that registers a key and uploads.
Hiding a key in the build would only delay that. The defence is therefore what
the service checks, not what the client hides:

- per-key and per-IP **rate limits** (§6);
- the **sanity checks** every upload must pass (§5);
- **declared vs verified** provenance (§5a), so a lap only the client vouches
  for is labelled as such and can be filtered out;
- **report, hide and ban** (§6) for whatever still gets through.

## 8. How it serves the features

**Boards and percentiles** (step 4): per combo, each driver's best valid lap;
the board shows the top 50, your row, and "your PB is in the top N %" (rank /
drivers). Boards are cached at the edge for 60 s. The pit wall and laps page
show the percentile as a chip; nothing else of the live screen changes.

**Ghost / compare** (step 3): "Compare with…" on a lap lists the board around
your time (5 above, the #1, your friends); picking one downloads and imports it,
then opens the normal compare page or loads it as the EVO/AC ghost.

**Friends — absorbs #250**: the friends list lives in laptrace (add by friend
code or handle), not on the service. The friends board is the same board query
filtered to those keys (`?keys=…`), so the service keeps no social graph, there
are no friend requests to accept, and removing a friend is local. That is the
user-friendly answer #250 was waiting for: no account, one code to share.

**Mastery community reference** (step 5): a new tier in references.rs, used
when a combo has **≥ 20 distinct drivers** on the current build: Club = faster
than the median (top 50 %), Pro = top 15 %, Alien = top 2 %. Order: Kunos
medals → **community** → AI at 100 % → your target → self. Thresholds are
recomputed daily on the service and cached locally, so mastery still works
offline with the last known values.

## 9. Phased plan

| Step | What | Size | Done when |
|---|---|---|---|
| 1 | This document | — | Approved or corrected |
| 2 | Service: Worker + D1 + R2; register key, upload, download, delete, board, percentiles; provenance and fingerprint columns in the board key; Worker secrets via `wrangler secret put`; check-public rule for private keys and API tokens; validation crate shared with laptrace; admin endpoints; privacy page; kill switch | M | Tests run the validation crate against real exported laps (pass) and edited ones (refused); deployed to a staging Worker |
| 3 | laptrace client: Settings ▸ Community (opt-in, handle, key, delete all), content fingerprints, auto-upload PBs, "Share" / "Remove" on lap rows, `source='community'` imports, Compare with… | M | Opt-in off: no network calls at all (tested). On: a fake_ac lap uploads, appears on the board, downloads back bit-identical at 20 Hz, deletes |
| 4 | Boards, "top N %" chips, declared/verified marks and filter, friends (codes, friends board), kudos, block/hide, report button; optional "Link GitHub" | M | Closes #250 |
| 5 | Community tier in mastery | S | Mastery shows the community level on a combo with ≥ 20 drivers, falls back below that |
| 6 | Verified sources: server-operator keys and results import; full-rate replay check | M | A lap matched by a server result, and one passing the replay check, both show ✓; a mismatched result is refused |

Each step is its own PR; the service lives in a new top-level folder
(`community/`) so the laptrace server and web app change only in steps 3–6.
Public builds ship with the feature present and off; the default service URL is
empty until the maintainer decides to run the public instance.

## Decisions (selected, provisional)

**Status (2026-12-04): on hold.** The defaults below are selected for now, but
nothing in §9 is being built yet: the feature is being rethought before step 2
starts. Revisit these decisions then.

1. Hosting: **Cloudflare Workers + D1 + R2**, paid plan from ~1,000 users.
2. Identity: **anonymous key pair + handle**; GitHub link optional, step 4.
3. Default upload when opted in: **new PBs only**, setup **not** shared.
4. Samples at **20 Hz**; full-rate laps never leave the PC.
5. Retention: **PB + 2 latest** per driver per combo.
6. EVO boards split by **major build**; AC boards do not.
7. Mastery community thresholds: **median / top 15 % / top 2 %**, from 20 drivers.
