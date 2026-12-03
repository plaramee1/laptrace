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

Preview: `site/build.sh && python3 -m http.server -d site/_site 8000`, then open
<http://localhost:8000>.

`.github/workflows/pages.yml` runs `build.sh` and deploys the result to GitHub
Pages on every push to `main` that touches the site or the screenshots. It
only runs in the public repository; Pages must be switched on there once
(Settings → Pages → Source: GitHub Actions).
