#!/usr/bin/env bash
# "A game is running" on the PC (#202): GPU training, cargo builds and deploys
# wait while one is (the PC hard-froze 4 times on 2026-12-02 with AC EVO beside
# GPU and build load).
#
# The game is found from each process's NAME — /proc/<pid>/comm and the file
# name of argv[0] — never its arguments, so a shell or pgrep whose command
# line mentions AssettoCorsaEVO.exe is not taken for the game (`pgrep -f`
# matched its own ssh shell that day). Same rules as
# crates/server/src/rigbusy.rs (the server's game-busy endpoint); this one needs no server.
#
# Run:    ml/rigbusy.sh            print the game and exit 1 if busy, exit 0 if free
#         ml/rigbusy.sh --wait     wait until no game runs, then exit 0
# Source: . ml/rigbusy.sh; rig_guard
#   rig_game         print "evo"/"ac"/"acc"/"rally" and succeed when a game runs
#   rig_guard        refuse (exit 3) while a game runs, then watch: if a game
#                    starts later, stop this script's children and exit 3.
#                    RIG_WAIT=1 waits for the game to close instead of refusing;
#                    LAPTRACE_IGNORE_GAME=1 skips the check entirely.
#   RIG_WATCH_S      seconds between checks while running (default 60)
#   RIG_PROC         the /proc to scan (tests)

rig_game_of() {
  local n=${1##*/}
  n=${n##*\\}
  n=$(printf '%s' "$n" | tr '[:upper:]' '[:lower:]')
  case "$n" in
    assettocorsaevo.exe | assettocorsaevo) echo evo ;;   # comm keeps 15 chars
    ac2-win64-shipping.exe | ac2-win64-shipp) echo acc ;;
    acs.exe | acs_x86.exe) echo ac ;;
    acr.exe) echo rally ;;
    *) return 1 ;;
  esac
}

rig_game() {
  local p comm arg0 g found=""
  for p in "${RIG_PROC:-/proc}"/[0-9]*; do
    comm=$(cat "$p/comm" 2>/dev/null) || continue
    if ! g=$(rig_game_of "$comm"); then
      arg0=$(tr '\0' '\n' <"$p/cmdline" 2>/dev/null | head -n1)
      g=$(rig_game_of "$arg0") || continue
    fi
    found=$g
    [[ "$g" != ac ]] && break # Content Manager's acs.exe may linger beside EVO
  done
  [[ -n "$found" ]] && echo "$found"
}

rig_wait_free() {
  local g
  while g=$(rig_game); do
    echo "rigbusy: $g is running: waiting for it to close (checking every ${RIG_WATCH_S:-60} s)" >&2
    sleep "${RIG_WATCH_S:-60}"
  done
}

rig_guard() {
  [[ "${LAPTRACE_IGNORE_GAME:-}" == 1 ]] && return 0
  local g
  if g=$(rig_game); then
    if [[ "${RIG_WAIT:-}" == 1 ]]; then
      rig_wait_free
    else
      echo "rigbusy: $g is running: close it first (GPU work beside a game froze the PC). RIG_WAIT=1 waits, LAPTRACE_IGNORE_GAME=1 overrides." >&2
      exit 3
    fi
  fi
  # Watch while the job runs; a game starting stops the job (resume from checkpoints).
  local main=$$
  (
    trap 'exit 0' TERM
    while sleep "${RIG_WATCH_S:-60}"; do
      kill -0 "$main" 2>/dev/null || exit 0
      if g=$(rig_game); then
        echo "rigbusy: $g started: stopping the job" >&2
        for c in $(pgrep -P "$main"); do
          [[ "$c" != "$BASHPID" ]] && kill -TERM "$c" 2>/dev/null
        done
        kill -TERM "$main" 2>/dev/null
        exit 0
      fi
    done
  ) &
  RIG_WATCHER=$!
  trap 'kill "$RIG_WATCHER" 2>/dev/null' EXIT
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  case "${1:-}" in
    --wait) rig_wait_free ;;
    "") if g=$(rig_game); then echo "$g"; exit 1; fi ;;
    *) sed -n '2,20p' "$0"; exit 2 ;;
  esac
fi
