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

## Licence

laptrace is GPL-3.0. By sending a pull request you agree that your
contribution is licensed under the GPL-3.0 as part of laptrace.
