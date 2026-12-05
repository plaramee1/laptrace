# Contributing to laptrace

Thanks for helping. laptrace is a hobby project for sim racers; issues and
pull requests are welcome.

## Before you start

- Open an issue first for anything bigger than a small fix, so we can agree on
  the shape before you write it.
- Linux and Windows are equal platforms. A change must not degrade either one;
  code that only makes sense on one goes behind the platform layer.
- The games are the source of truth. When you decode a new shared-memory field
  or game file, say in the PR (or in `docs/`) which game build you checked it
  against, and how.

## Build and test

```sh
cargo test -p laptrace-server                    # server tests (incl. tools/check-public.sh)
cargo build --release -p laptrace-bridge --target x86_64-pc-windows-gnu   # Linux cross-build of the bridge
cd web && npm install && npm test && npm run build
cd ml && python -m unittest discover -s tests -p "test_*.py"   # ML tests, in its venv
bash deploy/test-rigbusy-guard.sh                # the deploy game lock
```

Try a change without the game: run a test server on spare ports and the
synthetic feed, with the shakers off:

```sh
LAPTRACE_SHAKER=off ./target/release/laptrace-server --http-port 8520 --udp-port 8521 \
  --db /tmp/laptrace-test.db --web-dir web/dist
FAKE_LAP_S=10 FAKE_PORT=8521 ./target/release/examples/fake_ac   # 8 cars, race session
```

Never point a test server at your real database: copy it first.

## CI on your fork

`.github/workflows/ci.yml` runs on pull requests and on `main`, and picks the
machine from the repository's visibility:

- **Public repository** (a normal fork): GitHub's free hosted runners, Linux and
  Windows. Nothing to set up beyond enabling Actions on the fork.
- **Private repository**: your own self-hosted runner, so no paid Actions
  minutes are used. Register a runner under Settings → Actions → Runners and give
  it the label `laptrace`; without one, the job just waits in the queue. It needs
  Linux with Rust (in `~/.cargo`) with the `x86_64-pc-windows-gnu` target,
  MinGW-w64, Node.js, `bsdtar` and `pgrep`. It waits while a game is running on
  that machine, and keeps its build cache in `~/.cache/laptrace-target`.

A self-hosted runner executes whatever a pull request contains. Only use one on
a repository where you trust everyone who can open pull requests.

## Style

- Small, focused pull requests with a short description of what changed and
  how you checked it. Screenshots for anything visible.
- Rust: `cargo fmt`, no new warnings. TypeScript: the existing patterns, new
  styles in their own CSS file using the tokens in `web/src/theme.css`.
- UI text is short and plain. Speak to the driver as "you".
- The Assetto Corsa CSP app (`csp-app/`) and the server's decoders must agree
  byte for byte; bump `CSP_LAYOUT` / `BRIDGE_VERSION` when a layout changes.
- No personal paths, user names or host names in the tree:
  `tools/check-public.sh` fails the tests when it finds one. Use `~`, `$HOME`,
  an environment variable or a setting instead.

## Maintainers: syncing the public repo

Development happens in a private repo; the public repo gets a squashed
snapshot of its `main`. `tools/export-public.sh` builds it:

```sh
tools/export-public.sh <public-checkout>          # dry run: commits in a temp clone, prints the diff summary
tools/export-public.sh <public-checkout> --push   # commits "Sync <date>" in the checkout and pushes it
```

`<public-checkout>` is a clean clone of the public repo. Options: `--ref`
(default `main`), `--date`, `--keep` (keep the temp folder to inspect it).
The snapshot is `git archive` of the ref, minus the EVO exe-disassembly scripts
(`tools/evo-ghost` keeps only `ghost_dump.py` and a trimmed README), with
`"prLinks": false` in `web/whatsnew.json` (the PR numbers are the private
repo's), private PR and issue links turned into plain text, and references to
private issues (a hash and a number in brackets) dropped from Markdown. It
fails when `tools/check-public.sh` finds a personal string or a private link is
left, and lists the issue references it could not reword. `tools/test-export-public.sh` tests it (part of the server's
tests).

## Licence

laptrace is GPL-3.0. By sending a pull request you agree that your
contribution is licensed under the GPL-3.0 as part of laptrace.
