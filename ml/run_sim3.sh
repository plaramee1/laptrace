#!/usr/bin/env bash
# sim3 end to end, on the game PC (#98): reuses a sim2 run's DB copy, dataset and imitation,
# refits the dynamic car (sim3: physical yaw inertia, slick-range tyres, dead time,
# axle margin, brake balance), then per combo DAgger warm start from phase 3's
# policy (bc.py) -> PPO with the speed and randomisation curriculum -> ghosts -> report.
#
# GPU work only while no game process exists: checked every 2 min, a game appearing
# kills the job, which resumes (PPO from its checkpoint) once the game is gone.
# Everything runs under nice -n 19 ionice -c3.
#
# Usage: D=~/laptrace-ml/models/$(date +%F)-sim3 ml/run_sim3.sh
#   env: VENV, D (run dir, drive.py's layout), SIM2 (run dir to take data from),
#        OLD (phase-3 run dir), GPU, MINUTES (PPO per combo), ROUNDS (DAgger),
#        SPEED_START (governor start, default 0.7; empty = no speed curriculum),
#        NOGOV (combos trained without the governor, default both MX5 combos -- under it the MX5 went off
#        120 m from Lime Rock's start at every evaluation, so the curriculum never advanced)
set -u
cd "$(dirname "$0")"
VENV=${VENV:-$HOME/laptrace-ml/venv}
D=${D:?set D to the run directory, e.g. ~/laptrace-ml/models/2026-12-02-sim3}
SIM2=${SIM2:-$HOME/laptrace-ml/models/2026-12-02-sim2}
OLD=${OLD:-$HOME/laptrace-ml/models/2026-12-02}
GPU=${GPU:-3070}
NAME=${NAME:-$(basename "$D")}
PY="$VENV/bin/python"
GAMES='[A]ssettoCorsaEVO.exe|[a]cs.exe|[a]cr.exe|[A]C2-Win64-Shipping.exe'
COMBOS=(${COMBOS:-evo-kyalami-gp-ferrari_296_gt3 ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup ac-lilski_road_america-default-ks_mazda_mx5_cup})

game() { pgrep -f "$GAMES" >/dev/null; }
wait_free() { while game; do echo "$(date +%T) game running, waiting"; sleep 120; done; }
gated() {  # run "$@" niced; kill it if a game starts; return 0 when it finished on its own
  wait_free
  nice -n 19 ionice -c3 "$@" &
  local pid=$!
  while kill -0 $pid 2>/dev/null; do
    for _ in $(seq 24); do sleep 5; kill -0 $pid 2>/dev/null || break; done
    if game; then echo "$(date +%T) game started: stopping $pid"; kill $pid; wait $pid; return 1; fi
  done
  wait $pid
}

mkdir -p "$D/work"
[[ -f "$D/laptrace-copy.db" ]] || cp -a "$SIM2"/laptrace-copy.db* "$D/"
[[ -d "$D/work/data" ]] || cp -a "$SIM2/work/data" "$D/work/"
[[ -d "$D/work/runs" ]] || cp -a "$SIM2/work/runs" "$D/work/"
DB="$D/laptrace-copy.db"

[[ -f "$D/work/data/.sim3-fit" ]] || { until gated "$PY" -u -m laptrace_ml.dynamics --db "$DB" --data "$D/work/data"; do :; done; touch "$D/work/data/.sim3-fit"; }

for c in "${COMBOS[@]}"; do
  [[ -f "$D/work/bc/$c.bc.pt" ]] || until echo "$(date +%T) warm start $c" && gated "$PY" -u -m laptrace_ml.bc --db "$DB" --data "$D/work/data" \
      --init "$OLD/work/rl" --out "$D/work/bc" --combo "$c" --rounds "${ROUNDS:-16}" --epochs 6 --gpu "$GPU"; do :; done
  [[ -f "$D/work/rl/$c.rl.pt" ]] && { echo "$c already trained"; continue; }
  EXTRA=()
  [[ $c == ac-lilski_road_america* ]] && EXTRA=(--focus-at "$c=4270")
  SS=${SPEED_START-0.7}
  [[ " ${NOGOV-ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup ac-lilski_road_america-default-ks_mazda_mx5_cup} " == *" $c "* ]] && SS=""
  [[ -n "$SS" ]] && EXTRA+=(--speed-start "$SS" --rand-start 0.5)
  until echo "$(date +%T) train $c" && gated "$PY" -u -m laptrace_ml.rl --db "$DB" --data "$D/work/data" --imitation "$D/work/runs/seed0" \
      --init "$D/work/bc" --out "$D/work/rl" --gpu "$GPU" --updates 3000 --minutes "${MINUTES:-30}" --eval-every 20 \
      --kind dynamic --rand --resume --combo "$c" "${EXTRA[@]}"; do :; done
done
until gated "$PY" -m laptrace_ml.export_ghost --models "$D" --gpu "$GPU"; do :; done
until gated "$PY" -u -m laptrace_ml.report_sim3 --new "$D" --sim2 "$SIM2" --old "$OLD" --reports "$D/report" --name "$NAME" --gpu "$GPU"; do :; done
echo "$(date +%T) all done"
