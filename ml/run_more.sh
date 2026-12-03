#!/usr/bin/env bash
# Phase 3 for every other combo (#98): the RL driver for each track/car combo
# with enough valid player laps that has no phase-3 model yet, plus its pit-exit
# path and its ghost lap. Resumable, one combo at a time, GPU only while no game
# runs. Nothing is imported into the live server.
#
# Usage (on the game PC, from a copy of the repo):
#   ml/run_more.sh [name]          name defaults to <today>-more
# Writes ~/laptrace-ml/models/<name>/ (drive.py layout, like run_rl.sh's):
#   laptrace-copy.db        the DB copy (SQLite backup API, live DB opened read-only)
#   selection.json          every combo in the DB: trained, or why not
#   work/data               dataset (manifest.json = the combos trained here;
#                           manifest-all.json = every combo data.py could build)
#   work/runs/seed0         imitation GRUs     work/rl   PPO policies + trajectories
#   pitout/                 pit-exit paths (python -m laptrace_ml.pitout extract)
#   ghosts/                 ghost laps (export_ghost.py), NOT imported
#   train.log               everything, appended across resumes
# and the report to ml/reports/<name>/ in this copy.
#
# Env: MIN_VALID (6) valid player laps for a combo to qualify; EXTRA="combo ..."
# trains these too (below the bar: say why in the report); HAVE (colon list,
# default ~/laptrace-ml/models/2026-12-02) = runs whose combos are already
# done; MINUTES (20) and UPDATES (1000) per combo; VENV, SERVER, GPU as run_rl.sh
# (GPU=5070 when another job holds the 3070 Ti).
# Re-running picks up where it stopped: the DB copy, dataset and imitation are
# kept, finished combos are skipped and an interrupted combo resumes from its
# best policy so far (<combo>.partial.pt). A game starting stops the job
# (rig_guard); RIG_WAIT=1 (default here) waits for a running game to close
# before starting.
set -euo pipefail
cd "$(dirname "$0")"
NAME=${1:-$(date +%F)-more}
D=${D:-$HOME/laptrace-ml/models/$NAME}
mkdir -p "$D"
exec > >(tee -a "$D/train.log") 2>&1
echo "=== run_more.sh $NAME $(date '+%F %T')"
export RIG_WAIT=${RIG_WAIT:-1}
. ./rigbusy.sh && rig_guard # no GPU work while a game runs (#202)
VENV=${VENV:-$HOME/laptrace-ml/venv}
SERVER=${SERVER:-http://localhost:8420}
GPU=${GPU:-3070}
WORK=$D/work
DB_COPY=$D/laptrace-copy.db
HAVE=${HAVE:-$HOME/laptrace-ml/models/2026-12-02}
PY=(nice -n 19 ionice -c3 "$VENV/bin/python")

# One job per GPU: wait while another laptrace_ml training runs on the same card
# (--gpu $GPU on its command line; none given = 3070). Our own steps run in
# sequence, so none is ours. GPU=5070 trains beside a 3070 job.
gpu_wait() {
  local others p
  while others=$(for p in $(pgrep -f '[l]aptrace_ml\.(rl|train|realtrain)( |$)'); do
      a=$(tr '\0' ' ' </proc/$p/cmdline 2>/dev/null) || continue
      g=$(sed -n 's/.*--gpu \([^ ]*\).*/\1/p' <<<"$a"); [[ "${g:-3070}" == "$GPU" ]] && echo $p
    done | grep .); do
    echo "gpu_wait: another training is running (pid $(echo $others | tr '\n' ' ')): checking again in 2 min"
    sleep 120
    rig_wait_free
  done
}

if [[ ! -s "$DB_COPY" ]]; then
  "${PY[@]}" - "$DB_COPY" <<'PY'
import sqlite3, sys, os
src = sqlite3.connect("file:" + os.path.expanduser("~/.local/share/laptrace/laptrace.db") + "?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[1]); src.backup(dst); dst.close(); src.close()
PY
fi

if [[ ! -f "$WORK/data/manifest-all.json" ]]; then
  # Every combo with at least 4 usable laps (data.py's own floor).
  "${PY[@]}" -m laptrace_ml.data --db "$DB_COPY" --out "$WORK/data" --server "$SERVER" --combos 1000
  cp "$WORK/data/manifest.json" "$WORK/data/manifest-all.json"
fi

# Which combos: >= MIN_VALID valid player laps and no model in HAVE, plus EXTRA.
"${PY[@]}" - "$DB_COPY" "$WORK/data" "$D/selection.json" "${MIN_VALID:-6}" "$HAVE" "${EXTRA:-}" <<'PY'
import json, sqlite3, sys
from pathlib import Path
from laptrace_ml.data import combo_id
db, data, out, min_valid, have, extra = sys.argv[1:]
min_valid, extra = int(min_valid), extra.split()
built = set(json.loads((Path(data) / "manifest-all.json").read_text()))
done = {p.name[: -len(".rl.pt")]: str(p) for h in have.split(":") if h for p in Path(h).glob("work/rl/*.rl.pt")}
conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
rows = conn.execute("""select game, track, layout, car, sum(valid), count(*), min(case when valid then lap_ms end) from laps
    where source='player' and kind='timed' and excluded=0 group by 1,2,3,4 order by 5 desc, 6 desc""").fetchall()
sel, train = [], []
for game, track, layout, car, valid, n, best in rows:
    cid = combo_id(game, track, layout, car)
    r = dict(combo=cid, game=game, track=track, layout=layout, car=car, valid_laps=valid, timed_laps=n, best_ms=best)
    if cid in done:
        r["status"], r["why"] = "have", f"already trained: {done[cid]}"
    elif cid not in built:
        r["status"], r["why"] = "skip", "fewer than 4 usable timed laps (data.py)"
    elif valid >= min_valid:
        r["status"], r["why"] = "train", f">= {min_valid} valid laps"
    elif cid in extra:
        r["status"], r["why"] = "train", f"EXTRA: below the {min_valid}-valid-lap bar ({valid})"
    else:
        r["status"], r["why"] = "skip", f"only {valid} valid laps (< {min_valid})"
    if r["status"] == "train":
        train.append(cid)
    sel.append(r)
    print(f"{r['status']:5} {cid}: {valid} valid / {n} timed, {r['why']}")
Path(out).write_text(json.dumps(sel, indent=1))
(Path(data) / "manifest.json").write_text(json.dumps(train, indent=1))
PY
mapfile -t COMBOS < <("${PY[@]}" -c 'import json,sys; [print(c) for c in json.load(open(sys.argv[1]))]' "$WORK/data/manifest.json")
echo "combos to train: ${COMBOS[*]:-none}"

# Pit-exit paths for every combo in the DB that has pit departures (cheap, CPU).
mkdir -p "$D/pitout"
"${PY[@]}" -m laptrace_ml.pitout extract --db "$DB_COPY" --data "$WORK/data" --server "$SERVER" --out "$D/pitout" \
  >"$D/pitout/report.json.tmp" 2>"$D/pitout.err" || { cat "$D/pitout.err"; exit 1; }
mv "$D/pitout/report.json.tmp" "$D/pitout/report.json"
cat "$D/pitout/report.json"

[[ ${#COMBOS[@]} -eq 0 ]] && { echo "nothing to train"; exit 0; }

missing=0
for c in "${COMBOS[@]}"; do [[ -f "$WORK/runs/seed0/$c.gru.pt" ]] || missing=1; done
if [[ $missing == 1 ]]; then
  gpu_wait
  "${PY[@]}" -m laptrace_ml.train --data "$WORK/data" --out "$WORK/runs/seed0" --gpu "$GPU" --seed 0
fi
[[ -f "$WORK/simlap_check.json" ]] ||
  "${PY[@]}" -m laptrace_ml.check_simlap --db "$DB_COPY" --data "$WORK/data" --server "$SERVER" --out "$WORK/simlap_check.json"

for c in "${COMBOS[@]}"; do
  if [[ -f "$WORK/rl/$c.rl.pt" ]]; then echo "$c: done already"; continue; fi
  gpu_wait
  echo "=== $c $(date '+%F %T')"
  "${PY[@]}" -u -m laptrace_ml.rl --db "$DB_COPY" --data "$WORK/data" --imitation "$WORK/runs/seed0" --out "$WORK/rl" \
    --combo "$c" --kind point --resume --gpu "$GPU" --updates "${UPDATES:-1000}" --minutes "${MINUTES:-20}"
done

gpu_wait
"${PY[@]}" -m laptrace_ml.export_ghost --models "$D" --gpu "$GPU"
NOTES=()
[[ -f "reports/$NAME/notes.md" ]] && NOTES=(--notes "reports/$NAME/notes.md")
"${PY[@]}" -m laptrace_ml.report_rl --db "$DB_COPY" --data "$WORK/data" --imitation "$WORK/runs/seed0" --rl "$WORK/rl" \
  --check "$WORK/simlap_check.json" --reports reports --name "$NAME" --gpu "$GPU" "${NOTES[@]}"
cp "$D/selection.json" "reports/$NAME/selection.json"
echo "=== done $(date '+%F %T')"
