#!/usr/bin/env bash
# Phase 3 end to end, on the game PC: DB copy -> dataset -> imitation (seed 0) -> port
# check against simlap.rs -> PPO per combo -> report.
# Usage: ml/run_rl.sh [report-name]   (env: VENV, DB_COPY, SERVER, GPU, WORK, UPDATES, MINUTES)
set -euo pipefail
cd "$(dirname "$0")"
. ./rigbusy.sh && rig_guard # no GPU work while a game runs (#202)
VENV=${VENV:-$HOME/laptrace-ml/venv}
DB_COPY=${DB_COPY:-/tmp/laptrace-ml.db}
SERVER=${SERVER:-http://localhost:8420}
GPU=${GPU:-3070}
WORK=${WORK:-/tmp/laptrace-ml}
NAME=${1:-$(date +%F)-rl}
PY="$VENV/bin/python"

# A consistent copy through SQLite's backup API, opened read-only: the live
# database is never written.
"$PY" - "$DB_COPY" <<'PY'
import sqlite3, sys, os
src = sqlite3.connect("file:" + os.path.expanduser("~/.local/share/laptrace/laptrace.db") + "?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[1]); src.backup(dst); dst.close(); src.close()
PY

"$PY" -m laptrace_ml.data --db "$DB_COPY" --out "$WORK/data" --server "$SERVER"
"$PY" -m laptrace_ml.train --data "$WORK/data" --out "$WORK/runs/seed0" --gpu "$GPU" --seed 0
# The port against the Rust, through the server's GET /api/laps/{id}/sim (read only).
"$PY" -m laptrace_ml.check_simlap --db "$DB_COPY" --data "$WORK/data" --server "$SERVER" --out "$WORK/simlap_check.json"
"$PY" -u -m laptrace_ml.rl --db "$DB_COPY" --data "$WORK/data" --imitation "$WORK/runs/seed0" --out "$WORK/rl" \
  --gpu "$GPU" --updates "${UPDATES:-1000}" --minutes "${MINUTES:-25}"
NOTES=()
[[ -f "reports/$NAME/notes.md" ]] && NOTES=(--notes "reports/$NAME/notes.md")
"$PY" -m laptrace_ml.report_rl --db "$DB_COPY" --data "$WORK/data" --imitation "$WORK/runs/seed0" --rl "$WORK/rl" \
  --check "$WORK/simlap_check.json" --reports reports --name "$NAME" --gpu "$GPU" "${NOTES[@]}"
