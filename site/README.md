# Project website

The promo site published at <https://plaramee1.github.io/laptrace/>: plain
HTML and CSS, no framework, no ads or cookies, no web fonts; one anonymous GoatCounter visit counter (laptrace.goatcounter.com). Colours follow
`web/src/theme.css`.

- `index.html`, `style.css` — the page.
- `release.js` — links the newest release's zip and tarball on the Download
  section; without it the page keeps a plain link to the releases page.
- `architecture.svg` — the overview diagram of `docs/architecture.md` (linked from
  the docs; not shown on the page), rendered with mermaid-cli.
- `og.jpg` — the 1200×630 preview image for Reddit, Discord and others.
- `build.sh` — copies the page, the screenshots it uses from
  `docs/images/guide` and the app icons into `site/_site`, checks local links
  and the 3 MB budget.

## Retaking the pit wall picture

`docs/images/guide/pitwall.webp` (README, guide, site hero) and `og.jpg` show a
recorded race at Laguna Seca, replayed by `replay_ac` rather than the synthetic
oval of `fake_ac`:

1. Copy your database (`sqlite3 laptrace.db ".backup copy.db"`), replace your
   name in the copy, and pick a few consecutive timed laps of one track and car
   (`SELECT id, track, car, lap_ms FROM laps WHERE source='player'`). If they are
   EVO laps, set `game='ac'` on them in the copy so the map finds them.
2. Run a test server on the copy (another port, `LAPTRACE_SHAKER=off`), then
   `REPLAY_DB=copy.db REPLAY_LAPS=<ids> FAKE_PORT=<udp port> cargo run --release -p laptrace-server --example replay_ac`.
   It starts on lap 6 of 15 in third place out of 12 (`REPLAY_LAP`,
   `REPLAY_RACE_LAPS`, `REPLAY_POSITION`, `REPLAY_CARS`, `REPLAY_START`); the AI
   names are made up.
3. Open `#/pitwall` at 1440×900 in a muted headless browser once the first
   replayed lap is done (lap 7, fuel use measured), and take the frame when
   no brake cue covers the map. Save it with `cwebp -q 82`, and make `og.jpg` by
   scaling to 1200×750 and keeping the top 630 rows.

Preview: `site/build.sh && python3 -m http.server -d site/_site 8000`, then open
<http://localhost:8000>.

`.github/workflows/pages.yml` runs `build.sh` and deploys the result to GitHub
Pages on every push to `main` that touches the site or the screenshots. It
only runs in the public repository; Pages must be switched on there once
(Settings → Pages → Source: GitHub Actions).
