#!/usr/bin/env bash
# Sim-to-real for the RL driver (#249), on the PC running the game: shadow logs -> system identification of
# the sim3 car -> PPO fine-tune of the sim3 policy in the corrected car -> report.
#
#   D=~/laptrace-ml/models/$(date +%F)-sim2real ml/run_sim2real.sh
#
# Writes $D (a new dated dir beside the phase-3 runs; nothing existing is overwritten):
#   laptrace-copy.db   DB copy (SQLite backup API, the live DB opened read-only)
#   shadow/            shadow logs: copies of live sessions (SHADOW_LIVE) + shadow.py replays of real laps
#   sysid/<combo>.sysid.json   the fitted car, sim-vs-real error before/after on held-out laps
#   work/data          the sim3 dataset, with each combo's corrected car as <combo>.dyn.json
#   work/rl            <combo>.rl.pt (accepted) or <combo>.rejected.pt, <combo>.finetune.json
#   report/report.md   the report;  README.md only with FINISH=1 (= drive.py may pick these models)
#   train.log          everything, appended across resumes
#
# Env: BASE (the sim3 run, default ~/laptrace-ml/models/2026-12-02-sim3), COMBOS (default the
# two combos whose sim3 policy laps), SHADOW_LIVE (dir of live shadow logs to copy, default
# ~/.local/share/laptrace/mlshadow; read only), REPLAY (1: also replay real laps; 0: live logs only),
# LIMIT (laps replayed per combo, 40), GPU (3070 = GPU 0), UPDATES (400), MINUTES (20 per combo),
# FINISH (0), VENV.
#
# Load rule: every step waits while a game runs (process names, rigbusy.sh) and is killed if one
# starts (checked every 2 min), then resumes -- PPO from <combo>.partial.pt. The GPU step also waits
# while another job uses the same card. Everything runs under nice -n 19 ionice -c3.
set -u
cd "$(dirname "$0")"
VENV=${VENV:-$HOME/laptrace-ml/venv}
D=${D:?set D to the run directory, e.g. ~/laptrace-ml/models/$(date +%F)-sim2real}
BASE=${BASE:-$HOME/laptrace-ml/models/2026-12-02-sim3}
GPU=${GPU:-3070}
PY="$VENV/bin/python"
COMBOS=(${COMBOS:-evo-kyalami-gp-ferrari_296_gt3 ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup})
SHADOW_LIVE=${SHADOW_LIVE:-$HOME/.local/share/laptrace/mlshadow}
mkdir -p "$D/shadow" "$D/sysid"
exec > >(tee -a "$D/train.log") 2>&1
echo "=== run_sim2real.sh $(date '+%F %T') base $BASE combos ${COMBOS[*]}"
. ./rigbusy.sh
export RIG_WATCH_S=${RIG_WATCH_S:-120}

# Another job on the same GPU (setupsim, a training): wait. Known always-on processes are not jobs.
gpu_busy() {
  command -v nvidia-smi >/dev/null || return 1
  local idx uuid
  idx=$(nvidia-smi --query-gpu=index,name --format=csv,noheader | grep -i "$GPU" | head -1 | cut -d, -f1)
  [[ -n "$idx" ]] || return 1
  uuid=$(nvidia-smi -i "$idx" --query-gpu=uuid --format=csv,noheader)
  nvidia-smi --query-compute-apps=gpu_uuid,pid,process_name --format=csv,noheader | grep "$uuid" \
    | grep -v -e kwin -e owe-render -e laptrace-voice -e comfyui -e Xwayland | grep -v " $$," | grep .
}
gpu_wait() { while gpu_busy; do echo "$(date +%T) another job on the $GPU: waiting"; sleep 120; rig_wait_free; done; }

gated() {  # run "$@" niced; kill it if a game starts; 0 when it finished on its own
  rig_wait_free
  nice -n 19 ionice -c3 "$@" &
  local pid=$!
  while kill -0 $pid 2>/dev/null; do
    for _ in $(seq 24); do sleep 5; kill -0 $pid 2>/dev/null || break; done
    if rig_game >/dev/null; then echo "$(date +%T) game started: stopping $pid"; kill $pid; wait $pid; return 1; fi
  done
  wait $pid
}
retry() { local n=0; until gated "$@"; do n=$((n + 1)); [[ $n -ge 20 ]] && { echo "giving up after $n attempts: $*"; exit 1; }; done; }

DB="$D/laptrace-copy.db"
[[ -s "$DB" ]] || { rig_wait_free; nice -n 19 ionice -c3 "$PY" - "$DB" <<'PY'
import sqlite3, sys, os
src = sqlite3.connect("file:" + os.path.expanduser("~/.local/share/laptrace/laptrace.db") + "?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[1]); src.backup(dst); dst.close(); src.close()
PY
}

# 1. shadow logs: live sessions (copied, read only), then replays of real laps through the sim3 policy
if [[ -d "$SHADOW_LIVE" ]]; then
  mkdir -p "$D/shadow/live"
  cp -n "$SHADOW_LIVE"/*-live.jsonl "$D/shadow/live/" 2>/dev/null && echo "copied $(ls "$D/shadow/live" | wc -l) live shadow logs"
fi
for c in "${COMBOS[@]}"; do
  [[ "${REPLAY:-1}" == 1 ]] || break
  [[ -s "$D/shadow/$c-replay.jsonl" ]] && continue
  rm -f "$D/shadow/$c-replay.jsonl.part"
  echo "$(date +%T) shadow replay $c"
  # the combo's player laps with at least 10 s of driving (a 1-sample lap breaks the replay), the last LIMIT
  LAPS=$("$PY" - "$DB" "$c" "${LIMIT:-40}" <<'PY'
import sqlite3, sys
from laptrace_ml.data import COL, combo_id, decode_samples
db, combo, limit = sys.argv[1], sys.argv[2], int(sys.argv[3])
c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
ids = []
for i, g, t, l, car, blob in c.execute("select id, game, track, layout, car, samples from laps where source='player' and kind in ('timed','partial','outlap') order by recorded_at"):
    if combo_id(g, t, l, car) != combo:
        continue
    s = decode_samples(blob)
    if len(s) > 30 and s[-1, COL["t_ms"]] - s[0, COL["t_ms"]] >= 10000:
        ids.append(str(i))
print(",".join(ids[-limit:]))
PY
)
  [[ -n "$LAPS" ]] || { echo "$c: no player laps to replay"; continue; }
  retry "$PY" -m laptrace_ml.shadow replay --db "$DB" --laps "$LAPS" --models "$BASE" \
    --model "$BASE/work/rl/$c.rl.pt" --data "$BASE/work/data" --log "$D/shadow/$c-replay.jsonl.part"
  mv "$D/shadow/$c-replay.jsonl.part" "$D/shadow/$c-replay.jsonl"
done

# 2. system identification (CPU)
for c in "${COMBOS[@]}"; do
  [[ -s "$D/sysid/$c.sysid.json" ]] && continue
  echo "$(date +%T) sysid $c"
  retry "$PY" -u -m laptrace_ml.sysid --logs "$D/shadow" --data "$BASE/work/data" --db "$DB" --out "$D/sysid" --combo "$c"
done

# 3. fine-tune (GPU), resumable
for c in "${COMBOS[@]}"; do
  [[ -f "$D/work/rl/$c.finetune.json" ]] && { echo "$c already fine-tuned"; continue; }
  until gpu_wait && echo "$(date +%T) fine-tune $c" && gated "$PY" -u -m laptrace_ml.finetune_real train --base-run "$BASE" --run "$D" --db "$DB" \
      --combo "$c" --gpu "$GPU" --updates "${UPDATES:-400}" --minutes "${MINUTES:-20}"; do :; done
done

# 4. report
"$PY" -m laptrace_ml.finetune_real report --run "$D"
[[ "${FINISH:-0}" == 1 ]] && cp "$D/report/report.md" "$D/README.md" && echo "marked finished: drive.py may now pick these models"
echo "$(date +%T) all done: $D/report/report.md"
