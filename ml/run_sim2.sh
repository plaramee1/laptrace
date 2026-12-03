#!/usr/bin/env bash
# sim2 end to end, on the game PC: DB copy -> EVO edges from the game files -> dataset
# -> imitation (seed 0) -> dynamic car fit -> PPO with domain randomisation per
# combo -> ghosts -> report (new vs the phase-3 models in OLD).
# Usage: D=~/laptrace-ml/models/$(date +%F)-sim2 ml/run_sim2.sh
#   env: VENV, D (the run dir, drive.py's layout), OLD (phase-3 run dir), GPU, UPDATES, MINUTES, KINK
set -euo pipefail
cd "$(dirname "$0")"
. ./rigbusy.sh && rig_guard # no GPU work while a game runs (#202)
VENV=${VENV:-$HOME/laptrace-ml/venv}
D=${D:?set D to the run directory, e.g. ~/laptrace-ml/models/2026-12-02-sim2}
OLD=${OLD:-$HOME/laptrace-ml/models/2026-12-02}
GPU=${GPU:-3070}
NAME=${NAME:-$(basename "$D")}
PY="$VENV/bin/python"
WORK="$D/work"
mkdir -p "$WORK"

if [[ ! -f "$D/laptrace-copy.db" ]]; then
  # A consistent copy through SQLite's backup API, opened read-only.
  "$PY" - "$D/laptrace-copy.db" <<'PY'
import sqlite3, sys, os
src = sqlite3.connect("file:" + os.path.expanduser("~/.local/share/laptrace/laptrace.db") + "?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[1]); src.backup(dst); dst.close(); src.close()
PY
fi
DB="$D/laptrace-copy.db"

"$PY" -m laptrace_ml.edges --db "$DB" --out "$WORK/data"                       # EVO: the game's own edges
"$PY" -m laptrace_ml.data --db "$DB" --out "$WORK/data" --server "${SERVER:-http://localhost:8420}"   # AC: /api/track-edges (GET)
"$PY" -m laptrace_ml.train --data "$WORK/data" --out "$WORK/runs/seed0" --gpu "$GPU" --seed 0
"$PY" -u -m laptrace_ml.dynamics --db "$DB" --data "$WORK/data"
FOCUS=()
[[ -n "${KINK:-}" ]] && FOCUS=(--focus-at "$KINK")
"$PY" -u -m laptrace_ml.rl --db "$DB" --data "$WORK/data" --imitation "$WORK/runs/seed0" --out "$WORK/rl" \
  --gpu "$GPU" --updates "${UPDATES:-1000}" --minutes "${MINUTES:-25}" --kind dynamic --rand "${FOCUS[@]}"
"$PY" -m laptrace_ml.export_ghost --models "$D" --gpu "$GPU"
"$PY" -u -m laptrace_ml.report_sim2 --new "$D" --old "$OLD" --reports reports --name "$NAME" --gpu "$GPU"
