#!/usr/bin/env bash
# Create (or refresh) the race-engineer voice venv: Python 3.12 + Kokoro + torch,
# and faster-whisper for push-to-talk questions (#57; its small.en model, ~0.5 GB,
# downloads into ~/.cache/huggingface the first time laptrace-voice starts).
#   install.sh <venv-dir>
# Re-running is cheap when requirements.txt has not changed (stamp file).
set -euo pipefail
VENV=${1:?usage: install.sh <venv-dir>}
HERE=$(cd "$(dirname "$0")" && pwd)
UV=$(command -v uv || echo "$HOME/.local/share/mise/shims/uv")
STAMP="$VENV/.requirements.sha1"
want=$(sha1sum "$HERE/requirements.txt" | cut -d' ' -f1)
if [[ -x "$VENV/bin/python" && -f "$STAMP" && "$(cat "$STAMP")" == "$want" ]]; then
  echo "   voice venv up to date: $VENV"
  exit 0
fi
echo "== voice venv: $VENV (Kokoro + torch + faster-whisper, the first install downloads ~3 GB)"
# An existing venv is refreshed in place (uv refuses to create over it).
[[ -x "$VENV/bin/python" ]] || "$UV" venv --seed --python 3.12 "$VENV"
"$UV" pip install --python "$VENV/bin/python" -r "$HERE/requirements.txt"
echo "$want" >"$STAMP"
