#!/usr/bin/env bash
# The test gate for this repo (used by Klaiven's pre-merge check via .klay/verify.json,
# and handy by hand): the Rust workspace tests, the real-driver feature, the Windows
# bridge cross-build and the web tests + build.
#
# If ~/.config/laptrace/verify-host names an ssh host, the committed tree (HEAD) is sent
# there and tested in a fresh ~/laptrace-verify.XXXXXX folder on that machine (one per run, so
# two runs at once cannot clash) — for a setup where the computer you
# edit on has no Rust toolchain. Without that file it runs here.
# The test machine may also run the games: it waits while one is running.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)"

read -r -d '' GATE <<'SH'
export PATH=$HOME/.cargo/bin:$PATH
while pgrep -f '[A]ssettoCorsaEVO.exe|[a]cs.exe|[a]cr.exe|[A]C2-Win64-Shipping.exe' >/dev/null; do
  echo "verify: a game is running; waiting"; sleep 60
done
fail=0
export LAPTRACE_SHAKER=off
export CARGO_TARGET_DIR=$HOME/.cache/laptrace-verify-target  # survives between runs
cargo test -q --workspace --exclude laptrace-bridge || fail=1
cargo test -q -p laptrace-server --features real-driver || fail=1
if rustup target list --installed 2>/dev/null | grep -q x86_64-pc-windows-gnu; then
  cargo build -q -p laptrace-bridge --target x86_64-pc-windows-gnu || fail=1
fi
( cd web && npm install --silent --no-audit --no-fund && npm test && npm run build ) || fail=1
exit $fail
SH

host_file="$HOME/.config/laptrace/verify-host"
if [ -s "$host_file" ]; then
  host=$(head -n1 "$host_file")
  echo "verify: testing $(git rev-parse --short HEAD) on $host"
  gate64=$(printf '%s' "$GATE" | base64 | tr -d '\n')
  # One fixed folder, one run at a time (flock): tests bake CARGO_MANIFEST_DIR in at
  # compile time and cargo reuses them from the shared target dir, so a per-run
  # temp folder left them pointing at a deleted one. The gate runs from a file
  # with stdin closed: fed on bash's stdin, a test that read stdin ate the next
  # line of the gate (the real-driver run was silently skipped). `tar xm`: git
  # archive stamps files with the commit time, older than the last build when the
  # branch is older, so cargo kept the previous build and tested stale code.
  git archive HEAD | ssh -4 -o ConnectTimeout=15 "$host" \
    "mkdir -p ~/.cache && exec 9>~/.cache/laptrace-verify.lock && flock 9 && d=~/laptrace-verify && rm -rf \$d && mkdir \$d && cd \$d && tar xm && echo $gate64 | base64 -d > .verify-gate.sh && bash .verify-gate.sh </dev/null; rc=\$?; cd ~ && rm -rf \$d; exit \$rc"
else
  bash -c "$GATE"
fi
