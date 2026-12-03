#!/usr/bin/env bash
# deploy.sh's game lock (#202): no build or service restart while a game runs
# on the target PC — a PC hard-froze 4 times with a game beside build and GPU
# load. The game is found from process names (ml/rigbusy.sh), never
# `pgrep -f`, which matched its own ssh shell.
#
#   deploy/rigbusy-guard.sh <ssh host, or "" for this PC> <dry-run 0|1> [deploy.sh's args…]
# Exit 0: go ahead (no game, a dry run, or --even-if-game). Exit 3: refused.
set -uo pipefail
host=$1 dry=$2
shift 2
even=0
for a in "$@"; do [[ "$a" == --even-if-game ]] && even=1; done
here=$(cd "$(dirname "$0")" && pwd)

where=${host:-this PC}
if [[ -n "$host" ]]; then
  GAME=$(cat "$here/../ml/rigbusy.sh" - <<<'rig_game' | ssh -4 -o ConnectTimeout=8 "$host" bash -s) || exit 0
else
  GAME=$(cat "$here/../ml/rigbusy.sh" - <<<'rig_game' | bash -s) || exit 0
fi
[[ -n "$GAME" ]] || exit 0
if [[ "$even" == 1 ]]; then
  echo "warning: $GAME is running on $where; deploying anyway (--even-if-game)" >&2
elif [[ "$dry" == 1 ]]; then
  echo "note: $GAME is running on $where: a real deploy would refuse (--even-if-game overrides)" >&2
else
  echo "refused: $GAME is running on $where (building beside a game can freeze the PC). Close it, or pass --even-if-game." >&2
  exit 3
fi
