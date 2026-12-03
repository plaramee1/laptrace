#!/usr/bin/env bash
# Build the Linux tarball from a release build (#256). From the repo root, after
# `cargo build --release -p laptrace-server`, `cargo build --release -p
# laptrace-bridge --target x86_64-pc-windows-gnu` and `npm run build` in web/:
#   packaging/linux/package.sh v0.2.0 dist
set -euo pipefail
VERSION=${1:?usage: package.sh <version> [out-dir]}
OUT=${2:-dist}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
NAME="laptrace-$VERSION-linux-x64"
STAGE="$ROOT/target/package/$NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/ml" "$STAGE/voice" "$ROOT/$OUT"

need() { [[ -e $1 ]] || { echo "missing $1 (build it first)" >&2; exit 1; }; echo "$1"; }
install -m 755 "$(need "$ROOT/target/release/laptrace-server")" "$STAGE/"
# The bridge runs inside the game's Proton/Wine session.
install -m 644 "$(need "$ROOT/target/x86_64-pc-windows-gnu/release/laptrace-bridge.exe")" "$STAGE/"
cp -r "$(need "$ROOT/web/dist")" "$STAGE/web"
cp -r "$ROOT/ml/laptrace_ml" "$STAGE/ml/"
cp "$ROOT/ml/requirements.txt" "$ROOT/ml/README.md" "$STAGE/ml/"
find "$STAGE/ml" -name __pycache__ -type d -prune -exec rm -rf {} +
cp "$ROOT/deploy/laptrace-voice/server.py" "$ROOT/deploy/laptrace-voice/requirements.txt" "$STAGE/voice/"
cp -r "$ROOT/csp-app/laptrace" "$STAGE/csp-app-laptrace"
cp "$ROOT/packaging/linux/README.txt" "$STAGE/"
printf '%s' "$VERSION" >"$STAGE/VERSION"
tar -C "$ROOT/target/package" -czf "$ROOT/$OUT/$NAME.tar.gz" "$NAME"
echo "wrote $OUT/$NAME.tar.gz"
