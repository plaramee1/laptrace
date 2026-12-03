#!/usr/bin/env bash
# Phase 1 end to end, on the game PC: copy the DB, build the dataset, train, evaluate.
# Usage: ml/run.sh [report-name]     (env: VENV, DB_COPY, SERVER, GPU, SEEDS, WORK)
set -euo pipefail
cd "$(dirname "$0")"
. ./rigbusy.sh && rig_guard # no GPU work while a game runs (#202)
VENV=${VENV:-$HOME/laptrace-ml/venv}
DB_COPY=${DB_COPY:-/tmp/laptrace-ml.db}
SERVER=${SERVER:-http://localhost:8420}
GPU=${GPU:-3070}
WORK=${WORK:-/tmp/laptrace-ml}
NAME=${1:-$(date +%F)}
PY="$VENV/bin/python"

# A consistent copy through SQLite's backup API, opened read-only: the live
# database is never written.
"$PY" - "$DB_COPY" <<'PY'
import sqlite3, sys, os
src = sqlite3.connect("file:" + os.path.expanduser("~/.local/share/laptrace/laptrace.db") + "?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[1]); src.backup(dst); dst.close(); src.close()
PY

"$PY" -m laptrace_ml.data --db "$DB_COPY" --out "$WORK/data" --server "$SERVER"
SEEDS=${SEEDS:-3}
RUNS=()
for ((seed = 0; seed < SEEDS; seed++)); do
  "$PY" -m laptrace_ml.train --data "$WORK/data" --out "$WORK/runs/seed$seed" --gpu "$GPU" --seed "$seed"
  RUNS+=("$WORK/runs/seed$seed")
done
"$PY" -m laptrace_ml.evaluate --data "$WORK/data" --runs "${RUNS[@]}" --reports reports --name "$NAME"
