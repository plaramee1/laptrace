#!/usr/bin/env bash
# ml/rigbusy.sh against a fake /proc (#202). Run: bash ml/tests/test_rigbusy.sh
set -uo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
export RIG_PROC=$t/proc RIG_WATCH_S=1
fail=0
check() { if [[ "$2" == "$3" ]]; then echo "ok   $1"; else echo "FAIL $1: got '$2' want '$3'"; fail=1; fi; }
mkproc() { mkdir -p "$RIG_PROC/$1"; printf '%s\n' "$2" >"$RIG_PROC/$1/comm"; printf '%s\0-x\0' "$3" >"$RIG_PROC/$1/cmdline"; }

mkproc 10 bash "bash"   # bash -c "pgrep -f 'AssettoCorsaEVO.exe|acs.exe'"
printf 'bash\0-c\0pgrep -f AssettoCorsaEVO.exe\0' >"$RIG_PROC/10/cmdline"
"$here/rigbusy.sh"; check "a shell naming the game is free" "$?" 0

# Free: the job runs to the end.
out=$(bash -c ". '$here/rigbusy.sh'; rig_guard; echo ran" 2>&1); check "free: job runs" "$out" ran

mkproc 11 AssettoCorsaEVO 'Z:\EVO\AssettoCorsaEVO.exe'
check "evo found" "$("$here/rigbusy.sh")" evo
"$here/rigbusy.sh" >/dev/null; check "busy exits 1" "$?" 1
bash -c ". '$here/rigbusy.sh'; rig_guard; echo ran" >/dev/null 2>&1; check "busy: refused with 3" "$?" 3
out=$(LAPTRACE_IGNORE_GAME=1 bash -c ". '$here/rigbusy.sh'; rig_guard; echo ran" 2>/dev/null); check "override runs" "$out" ran

# RIG_WAIT=1: waits until the game closes, then runs.
( sleep 2; rm -rf "$RIG_PROC/11" ) &
out=$(RIG_WAIT=1 bash -c ". '$here/rigbusy.sh'; rig_guard; echo ran" 2>/dev/null); check "wait then run" "$out" ran

# A game starting mid-job stops the job and its children.
( sleep 2; mkproc 12 acs.exe 'C:\ac\acs.exe' ) &
start=$SECONDS
bash -c ". '$here/rigbusy.sh'; rig_guard; sleep 30; echo finished" >"$t/out" 2>&1
rc=$?
check "game appears: job stopped" "$(grep -c finished "$t/out")" 0
[[ $((SECONDS - start)) -lt 10 ]]; check "stopped within seconds (rc $rc)" "$?" 0
sleep 1
check "no sleep 30 left behind" "$(pgrep -fc '[s]leep 30' || true)" 0
exit $fail
